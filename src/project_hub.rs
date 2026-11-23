//! Hub compartilhado de serviços de projeto (L2): 1 pool LSP (`LspCodeIntelligence`)
//! e 1 `McpManager` por `canonical_cwd`, compartilhados entre todas as abas,
//! subagentes e membros de Swarm sem multiplicar processos filhos.
//!
//! - Worktrees distintos têm `canonical_cwd` distintos -> recebem `McpManager`
//!   próprio (evitando contaminação de servidores stdio/roots), enquanto o
//!   `LspProcessPool` já isola internamente por `PoolKey { root, server_id, config_hash }`.
//! - Membros de Swarm adicionam seu servidor in-process `slim_swarm` como
//!   *session overlay* sobre o `McpHandle` compartilhado, sem nunca poluir
//!   sessões vizinhas nem derrubar o hub no `disconnect_all()`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use slim_cli::{CodeIntelligenceHandle, McpHandle};

const DESKTOP_LSP_MAX_SERVERS_FLOOR: usize = 8;

struct McpHubEntry {
    stamp: u64,
    handle: McpHandle,
}

struct ProjectServiceHub {
    lsp: Mutex<Option<(u64, CodeIntelligenceHandle)>>,
    mcp_by_cwd: Mutex<HashMap<PathBuf, McpHubEntry>>,
}

static HUB: OnceLock<ProjectServiceHub> = OnceLock::new();

fn hub() -> &'static ProjectServiceHub {
    HUB.get_or_init(|| ProjectServiceHub {
        lsp: Mutex::new(None),
        mcp_by_cwd: Mutex::new(HashMap::new()),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn canonical_key(cwd: &Path) -> PathBuf {
    std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf())
}

/// Retorna o `CodeIntelligenceHandle` compartilhado do processo (criando ou
/// renovando quando `trust_epoch` muda).
pub fn shared_code_intelligence(cwd: &Path, trust_epoch: u64) -> Option<CodeIntelligenceHandle> {
    let mut slot = lock(&hub().lsp);
    if let Some((epoch, handle)) = slot.as_ref()
        && *epoch == trust_epoch
    {
        return Some(handle.clone());
    }
    let fresh = slim_cli::build_project_code_intelligence(cwd, false, DESKTOP_LSP_MAX_SERVERS_FLOOR)?;
    // Se substituirmos um handle antigo por mudança de trust, deixamos os motores
    // já em voo terminarem com a referência anterior e os novos usam o novo pool.
    *slot = Some((trust_epoch, fresh.clone()));
    Some(fresh)
}

/// Retorna o `McpHandle` compartilhado para o checkout `cwd`, reconciliando
/// uma única vez quando `config_stamp` muda.
pub fn shared_mcp(cwd: &Path, config_stamp: u64) -> Option<McpHandle> {
    let key = canonical_key(cwd);
    {
        let map = lock(&hub().mcp_by_cwd);
        if let Some(entry) = map.get(&key) {
            if entry.stamp == config_stamp {
                return Some(entry.handle.clone());
            }
            let handle = entry.handle.clone();
            drop(map);
            let _ = slim_cli::reconcile_project_mcp_handle(&handle, &key, false, None);
            let mut map = lock(&hub().mcp_by_cwd);
            if let Some(entry) = map.get_mut(&key) {
                entry.stamp = config_stamp;
            }
            return Some(handle);
        }
    }
    let built = slim_cli::build_project_mcp_handle(&key, false, None).ok()??;
    let mut map = lock(&hub().mcp_by_cwd);
    let entry = map.entry(key).or_insert(McpHubEntry {
        stamp: config_stamp,
        handle: built,
    });
    Some(entry.handle.clone())
}

/// Reconcilia o(s) `McpHandle`(s) compartilhado(s) uma única vez após alteração
/// em `slim.toml` ou confiança do projeto, evitando N reconciliações paralelas.
pub fn reconcile_mcp(cwd: Option<&Path>, new_stamp: u64) -> usize {
    let targets: Vec<(PathBuf, McpHandle)> = {
        let map = lock(&hub().mcp_by_cwd);
        let filter = cwd.map(canonical_key);
        map.iter()
            .filter(|(k, _)| filter.as_ref().is_none_or(|f| f == *k))
            .map(|(k, e)| (k.clone(), e.handle.clone()))
            .collect()
    };
    let mut count = 0;
    for (dir, handle) in targets {
        if slim_cli::reconcile_project_mcp_handle(&handle, &dir, false, None).is_ok() {
            count += 1;
            let mut map = lock(&hub().mcp_by_cwd);
            if let Some(entry) = map.get_mut(&dir) {
                entry.stamp = new_stamp;
            }
        }
    }
    count
}

/// Encerra todos os servidores MCP e LSP gerenciados pelo hub no fechamento do app.
pub fn shutdown_all() {
    let mcps: Vec<McpHandle> = {
        let mut map = lock(&hub().mcp_by_cwd);
        map.drain().map(|(_, e)| e.handle).collect()
    };
    for handle in mcps {
        handle.disconnect_all_blocking();
    }
    let lsp = lock(&hub().lsp).take().map(|(_, h)| h);
    if let Some(handle) = lsp {
        handle.shutdown_blocking();
    }
}
