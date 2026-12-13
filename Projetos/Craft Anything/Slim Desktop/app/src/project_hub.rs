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

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use slim_cli::{CodeIntelligenceHandle, LspPoolHandle, McpHandle};

const DESKTOP_LSP_MAX_SERVERS_FLOOR: usize = 8;
const MIN_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

struct LspHubEntry {
    config_stamp: u64,
    trust_epoch: u64,
    handle: Option<CodeIntelligenceHandle>,
}

struct McpHubEntry {
    stamp: u64,
    handle: McpHandle,
}

#[derive(Default)]
struct LspHubState {
    pool_gen: u64,
    lsp_pool: Option<LspPoolHandle>,
    lsp_by_cwd: HashMap<PathBuf, LspHubEntry>,
}

#[derive(Default)]
struct McpHubState {
    mcp_gen: u64,
    by_cwd: HashMap<PathBuf, McpHubEntry>,
    inflight: HashSet<PathBuf>,
}

struct ProjectServiceHub {
    lsp: Mutex<LspHubState>,
    mcp: Mutex<McpHubState>,
    mcp_cv: Condvar,
}

impl ProjectServiceHub {
    fn new() -> Self {
        Self {
            lsp: Mutex::new(LspHubState::default()),
            mcp: Mutex::new(McpHubState::default()),
            mcp_cv: Condvar::new(),
        }
    }

    fn shared_code_intelligence(
        &self,
        cwd: &Path,
        config_stamp: u64,
        trust_epoch: u64,
    ) -> Option<CodeIntelligenceHandle> {
        let key = canonical_path_or_self(cwd);
        loop {
            let (pool_gen, pool) = {
                let mut state = lock(&self.lsp);
                if let Some(entry) = state.lsp_by_cwd.get(&key)
                    && entry.config_stamp == config_stamp
                    && entry.trust_epoch == trust_epoch
                {
                    return entry.handle.clone();
                }
                let pool = state
                    .lsp_pool
                    .get_or_insert_with(|| {
                        slim_cli::build_shared_lsp_pool(DESKTOP_LSP_MAX_SERVERS_FLOOR)
                    })
                    .clone();
                (state.pool_gen, pool)
            };
            let fresh = slim_cli::build_project_code_intelligence_with_pool(&key, false, &pool);
            let mut state = lock(&self.lsp);
            // Se `shutdown_all` rodou enquanto construíamos fora do lock,
            // `pool` já foi fechado: descarte `fresh` e tente com o novo pool.
            if state.pool_gen != pool_gen {
                continue;
            }
            if let Some(existing) = state.lsp_by_cwd.get(&key) {
                // Outra thread já construiu para a mesma `(config_stamp, trust_epoch)`
                // ou para uma `trust_epoch` mais recente: devolve o handle existente
                // sem duplicar instâncias nem sobrescrever/apagar uma entrada mais nova.
                if existing.trust_epoch > trust_epoch
                    || (existing.trust_epoch == trust_epoch
                        && existing.config_stamp == config_stamp)
                {
                    return existing.handle.clone();
                }
            }
            // Substituir o manager leve não derruba nem vaza processos: todos
            // compartilham `pool`, que reaproveita servidores com mesma PoolKey
            // e encerra os obsoletos graciosamente por idle timeout ou shutdown.
            state.lsp_by_cwd.insert(
                key,
                LspHubEntry {
                    config_stamp,
                    trust_epoch,
                    handle: fresh.clone(),
                },
            );
            return fresh;
        }
    }

    fn shutdown_all(&self, deadline: Instant) {
        let mcps: Vec<McpHandle> = {
            let mut state = lock(&self.mcp);
            state.mcp_gen = state.mcp_gen.wrapping_add(1);
            let drained = state.by_cwd.drain().map(|(_, e)| e.handle).collect();
            self.mcp_cv.notify_all();
            drained
        };
        let lsp_pool = {
            let mut state = lock(&self.lsp);
            state.pool_gen = state.pool_gen.wrapping_add(1);
            state.lsp_by_cwd.clear();
            state.lsp_pool.take()
        };
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(MIN_SHUTDOWN_GRACE);
        slim_cli::shutdown_handles_blocking(mcps, lsp_pool, left);
    }

    fn shared_mcp(&self, cwd: &Path, config_stamp: u64) -> Option<McpHandle> {
        let key = canonical_path_or_self(cwd);
        loop {
            let (mcp_gen, existing_to_reconcile) = {
                let mut state = lock(&self.mcp);
                while state.inflight.contains(&key) {
                    state = self.mcp_cv.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                if let Some(entry) = state.by_cwd.get(&key) {
                    if entry.stamp == config_stamp {
                        return Some(entry.handle.clone());
                    }
                    let handle = entry.handle.clone();
                    state.inflight.insert(key.clone());
                    (state.mcp_gen, Some(handle))
                } else {
                    state.inflight.insert(key.clone());
                    (state.mcp_gen, None)
                }
            };
            let mut guard = McpInflightGuard {
                hub: self,
                key: key.clone(),
                armed: true,
            };

            if let Some(handle) = existing_to_reconcile {
                let reconciled =
                    slim_cli::reconcile_project_mcp_handle(&handle, &key, false, None).is_ok();
                let stale = {
                    let mut state = lock(&self.mcp);
                    state.inflight.remove(&key);
                    guard.armed = false;
                    self.mcp_cv.notify_all();
                    if state.mcp_gen != mcp_gen {
                        true
                    } else {
                        if reconciled && let Some(entry) = state.by_cwd.get_mut(&key) {
                            entry.stamp = config_stamp;
                        }
                        false
                    }
                };
                if stale {
                    slim_cli::shutdown_handles_blocking(vec![handle], None, MIN_SHUTDOWN_GRACE);
                    continue;
                }
                return Some(handle);
            }

            let built = slim_cli::build_project_mcp_handle(&key, false, None)
                .ok()
                .flatten();
            let mut stale_built = None;
            let result = {
                let mut state = lock(&self.mcp);
                state.inflight.remove(&key);
                guard.armed = false;
                self.mcp_cv.notify_all();
                if state.mcp_gen != mcp_gen {
                    stale_built = built;
                    Err(())
                } else if let Some(built) = built {
                    let entry = state.by_cwd.entry(key.clone()).or_insert(McpHubEntry {
                        stamp: config_stamp,
                        handle: built,
                    });
                    Ok(Some(entry.handle.clone()))
                } else {
                    Ok(None)
                }
            };
            if let Some(orphan) = stale_built {
                slim_cli::shutdown_handles_blocking(vec![orphan], None, MIN_SHUTDOWN_GRACE);
            }
            if let Ok(out) = result {
                return out;
            }
        }
    }
}

static HUB: OnceLock<ProjectServiceHub> = OnceLock::new();

fn hub() -> &'static ProjectServiceHub {
    HUB.get_or_init(ProjectServiceHub::new)
}

use crate::util::{canonical_path_or_self, lock_unpoisoned as lock};

struct McpInflightGuard<'a> {
    hub: &'a ProjectServiceHub,
    key: PathBuf,
    armed: bool,
}

impl Drop for McpInflightGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = lock(&self.hub.mcp);
            state.inflight.remove(&self.key);
            self.hub.mcp_cv.notify_all();
        }
    }
}

/// Retorna o `CodeIntelligenceHandle` isolado por `canonical_cwd` (mantendo um
/// único `LspProcessPool` global compartilhado entre projetos, mas respeitando
/// o `slim.toml` e a decisão de confiança de cada workspace).
pub fn shared_code_intelligence(
    cwd: &Path,
    config_stamp: u64,
    trust_epoch: u64,
) -> Option<CodeIntelligenceHandle> {
    hub().shared_code_intelligence(cwd, config_stamp, trust_epoch)
}

/// Retorna o `McpHandle` compartilhado para o checkout `cwd`, reconciliando
/// uma única vez quando `config_stamp` muda.
pub fn shared_mcp(cwd: &Path, config_stamp: u64) -> Option<McpHandle> {
    hub().shared_mcp(cwd, config_stamp)
}

/// Reconcilia o(s) `McpHandle`(s) compartilhado(s) uma única vez após alteração
/// em `slim.toml` ou confiança do projeto, evitando N reconciliações paralelas.
/// Devolve o conjunto de diretórios canônicos realmente reconciliados no hub.
pub fn reconcile_mcp(cwd: Option<&Path>, stamp_for: impl Fn(&Path) -> u64) -> HashSet<PathBuf> {
    let hub = hub();
    let filter = cwd.map(canonical_path_or_self);
    let dirs: Vec<PathBuf> = {
        let state = lock(&hub.mcp);
        state
            .by_cwd
            .keys()
            .filter(|k| filter.as_ref().is_none_or(|f| f == *k))
            .cloned()
            .collect()
    };
    let mut reconciled = HashSet::new();
    for dir in dirs {
        let Some((mcp_gen, handle)) = ({
            let mut state = lock(&hub.mcp);
            while state.inflight.contains(&dir) {
                state = hub.mcp_cv.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            let Some(handle) = state.by_cwd.get(&dir).map(|e| e.handle.clone()) else {
                continue;
            };
            state.inflight.insert(dir.clone());
            Some((state.mcp_gen, handle))
        }) else {
            continue;
        };
        let mut guard = McpInflightGuard {
            hub,
            key: dir.clone(),
            armed: true,
        };
        let pre_stamp = stamp_for(&dir);
        let ok = slim_cli::reconcile_project_mcp_handle(&handle, &dir, false, None).is_ok();
        let stale = {
            let mut state = lock(&hub.mcp);
            state.inflight.remove(&dir);
            guard.armed = false;
            hub.mcp_cv.notify_all();
            if state.mcp_gen != mcp_gen {
                true
            } else {
                if ok && let Some(entry) = state.by_cwd.get_mut(&dir) {
                    entry.stamp = pre_stamp;
                }
                false
            }
        };
        if stale {
            slim_cli::shutdown_handles_blocking(vec![handle], None, MIN_SHUTDOWN_GRACE);
        } else if ok {
            reconciled.insert(dir);
        }
    }
    reconciled
}

/// Encerra todos os servidores MCP e LSP gerenciados pelo hub no fechamento do
/// app, respeitando `deadline` e limpando o pool para permitir reinicialização
/// limpa em testes ou reabertura no mesmo processo.
pub fn shutdown_all(deadline: Instant) {
    hub().shutdown_all(deadline);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn shared_code_intelligence_deduplicates_isolates_and_rebuilds_cleanly() {
        let hub = Arc::new(ProjectServiceHub::new());
        let ws_a = crate::util::TestDir::new("hub-a");
        let ws_b = crate::util::TestDir::new("hub-b");
        std::fs::write(ws_b.join("slim.toml"), "[lsp]\nenabled = false\n").unwrap();

        let a1 = hub
            .shared_code_intelligence(&ws_a, 100, 1)
            .expect("default LSP enabled");
        let a2 = hub
            .shared_code_intelligence(&ws_a, 100, 1)
            .expect("cached handle");
        assert_eq!(a1, a2, "same (cwd, stamp, trust_epoch) reuses exact handle");

        // Workspace B disabled LSP via slim.toml: isolated from A and cached as None.
        assert!(hub.shared_code_intelligence(&ws_b, 100, 1).is_none());
        assert!(hub.shared_code_intelligence(&ws_b, 100, 1).is_none());

        // Bumping trust_epoch rebuilds A with a distinct manager handle.
        let a3 = hub
            .shared_code_intelligence(&ws_a, 100, 2)
            .expect("rebuilt handle");
        assert_ne!(a1, a3);

        // Concurrent calls at a fresh epoch deduplicate to the exact same handle.
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let h = Arc::clone(&hub);
                let p = ws_a.path().to_path_buf();
                std::thread::spawn(move || h.shared_code_intelligence(&p, 200, 3))
            })
            .collect();
        let handles: Vec<_> = threads
            .into_iter()
            .map(|t| t.join().unwrap().unwrap())
            .collect();
        for h in &handles[1..] {
            assert_eq!(&handles[0], h, "concurrent callers share one handle");
        }

        // Shutdown clears the pool without poisoning future initializations.
        hub.shutdown_all(Instant::now() + Duration::from_secs(2));
        let after_shutdown = hub.shared_code_intelligence(&ws_a, 300, 4);
        assert!(
            after_shutdown.is_some(),
            "pool must reinitialize cleanly after shutdown_all"
        );
        hub.shutdown_all(Instant::now() + Duration::from_secs(2));
    }
}
