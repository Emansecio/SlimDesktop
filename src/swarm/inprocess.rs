//! Comunicação em processo entre os agentes do Swarm e o `Engine` no Slim Desktop.
//!
//! Substitui os antigos processos filhos `--swarm-mcp` e o polling de 100 ms em disco:
//! - Chamadas `team` vão por fila em memória (`tokio::sync::oneshot`) e acordam o app
//!   na hora via `crate::agent::wake()`.
//! - Chamadas `board_post` e `board_read` rodam direto no processo em memória + append no
//!   `board.jsonl`, acordando o app imediatamente após cada post.
//! - Quando não há bomba do app ativa (ex.: testes isolados / `--swarm-mcp` manual),
//!   o `MemberTools::team` cai no fallback de arquivo normalmente.

use super::mcp::ToolHost;
use super::tools::MemberTools;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::oneshot;

/// Pedido de `team` enviado por um agente ao `Engine` do app em memória.
pub struct SwarmRpc {
    pub dir: PathBuf,
    pub actor: String,
    pub args: Value,
    pub reply: oneshot::Sender<Result<String, String>>,
}

static PENDING_RPCS: LazyLock<Mutex<Vec<SwarmRpc>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static SYNCED_CURSORS: LazyLock<Mutex<HashMap<(PathBuf, String), u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Indica se há pelo menos um `App` vivo drenando `PENDING_RPCS`.
static HUB_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mark_hub_active() {
    HUB_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
}

use crate::util::lock_unpoisoned as lock;

pub fn has_pending_rpcs() -> bool {
    !lock(&PENDING_RPCS).is_empty()
}

pub fn take_rpcs() -> Vec<SwarmRpc> {
    mark_hub_active();
    let mut guard = lock(&PENDING_RPCS);
    still_wanted(std::mem::take(&mut *guard))
}

/// Só os pedidos que ainda têm quem espere a resposta. Quem desistiu (o turno foi parado, ou os
/// 30 s passaram e o agente ouviu "tente de novo") não é atendido: fazer depois criaria agentes
/// que ninguém pediu mais, ou em dobro.
fn still_wanted(rpcs: Vec<SwarmRpc>) -> Vec<SwarmRpc> {
    rpcs.into_iter().filter(|r| !r.reply.is_closed()).collect()
}

/// Atualiza o cursor sincronizado após Push Delivery (`Engine`), para a instância em
/// memória de `MemberTools` não retroceder nem reler posts já entregues inline.
pub fn sync_member_cursor(dir: &Path, member: &str, cursor: u64) {
    let mut map = lock(&SYNCED_CURSORS);
    let key = (dir.to_path_buf(), member.to_string());
    let slot = map.entry(key).or_insert(0);
    if cursor > *slot {
        *slot = cursor;
    }
}

pub fn synced_member_cursor(dir: &Path, member: &str) -> Option<u64> {
    lock(&SYNCED_CURSORS)
        .get(&(dir.to_path_buf(), member.to_string()))
        .copied()
}

/// Remove o cursor em memória de um membro removido ou de todo um swarm (ex.: reinício de quadro).
pub fn clear_member_cursor(dir: &Path, member: &str) {
    lock(&SYNCED_CURSORS).remove(&(dir.to_path_buf(), member.to_string()));
}

pub fn clear_swarm_cursors(dir: &Path) {
    lock(&SYNCED_CURSORS).retain(|(d, _), _| d != dir);
}

#[derive(Default)]
struct RestartState {
    epoch: u64,
    hashes: Vec<u64>,
}

struct HashWriter(std::collections::hash_map::DefaultHasher);

impl std::io::Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::hash::Hasher;
        self.0.write(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn entry_hash(e: &super::board::Entry) -> u64 {
    use std::hash::Hasher;
    let mut w = HashWriter(std::collections::hash_map::DefaultHasher::new());
    let _ = serde_json::to_writer(&mut w, e);
    w.0.finish()
}

static RESTART_EPOCHS: LazyLock<Mutex<HashMap<PathBuf, RestartState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cache compartilhado em memória de `board.jsonl` entre `MemberTools` no mesmo processo,
/// evitando N+1 leituras de disco e N+1 cópias completas de `Vec<Entry>` / `Roster`.
pub(super) struct SharedBoardCache {
    pub(super) offset: u64,
    pub(super) restarts: u64,
    pub(super) entries: Vec<super::board::Entry>,
    pub(super) roster: super::roster::Roster,
}

static SHARED_BOARDS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<SharedBoardCache>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn shared_board(dir: &Path) -> Arc<Mutex<SharedBoardCache>> {
    let mut map = lock(&SHARED_BOARDS);
    Arc::clone(map.entry(dir.to_path_buf()).or_insert_with(|| {
        Arc::new(Mutex::new(SharedBoardCache {
            offset: 0,
            restarts: 0,
            entries: Vec::new(),
            roster: super::roster::Roster::default(),
        }))
    }))
}

/// Remove todos os caches globais em memória associados a um swarm encerrado/arquivado/apagado.
pub fn evict_swarm(dir: &Path) {
    clear_swarm_cursors(dir);
    lock(&RESTART_EPOCHS).remove(dir);
    lock(&SHARED_BOARDS).remove(dir);
}

pub fn swarm_epoch(dir: &Path) -> u64 {
    lock(&RESTART_EPOCHS).get(dir).map_or(0, |s| s.epoch)
}

pub fn bump_swarm_epoch(dir: &Path) {
    let mut map = lock(&RESTART_EPOCHS);
    let slot = map.entry(dir.to_path_buf()).or_default();
    slot.epoch = slot.epoch.saturating_add(1);
    slot.hashes.clear();
}

pub fn record_swarm_entries(dir: &Path, start: usize, entries: &[super::board::Entry]) {
    let mut map = lock(&RESTART_EPOCHS);
    let slot = map.entry(dir.to_path_buf()).or_default();
    slot.hashes.truncate(start);
    slot.hashes.extend(entries.iter().map(entry_hash));
}

pub fn matches_swarm_board(dir: &Path, prev_epoch: u64, entries: &[super::board::Entry]) -> bool {
    let map = lock(&RESTART_EPOCHS);
    let Some(state) = map.get(dir) else {
        return false;
    };
    state.epoch != prev_epoch
        && !state.hashes.is_empty()
        && entries.len() >= state.hashes.len()
        && entries
            .iter()
            .zip(state.hashes.iter())
            .all(|(e, h)| entry_hash(e) == *h)
}

struct InProcessSwarmHandler {
    dir: PathBuf,
    member: String,
    tools: Arc<Mutex<MemberTools>>,
    instructions: String,
}

impl slim_cli::InProcessMcpToolHandler for InProcessSwarmHandler {
    fn instructions(&self) -> String {
        self.instructions.clone()
    }

    fn call(
        &self,
        name: String,
        arguments: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send>> {
        if name == "team" && HUB_ACTIVE.load(std::sync::atomic::Ordering::Acquire) {
            let dir = self.dir.clone();
            let actor = self.member.clone();
            let tools = Arc::clone(&self.tools);
            return Box::pin(async move {
                // Valida argumentos em thread bloqueante para não prender workers do Tokio com
                // mutex síncrono e leitura de disco (`refresh`).
                let tools_validate = Arc::clone(&tools);
                let args_validate = arguments.clone();
                tokio::task::spawn_blocking(move || {
                    let mut guard = lock(&tools_validate);
                    guard.validate_team_call(&args_validate)
                })
                .await
                .map_err(|e| format!("swarm validation task failed: {e}"))??;
                let (tx, rx) = oneshot::channel();
                {
                    let mut queue = lock(&PENDING_RPCS);
                    queue.push(SwarmRpc {
                        dir: dir.clone(),
                        actor: actor.clone(),
                        args: arguments,
                        reply: tx,
                    });
                }
                crate::agent::wake();
                let res = tokio::time::timeout(super::tools::REQUEST_TIMEOUT, rx)
                    .await
                    .map_err(|_| {
                        "Slim Desktop did not answer in time (is it open?). Try again in a moment."
                            .to_string()
                    })
                    .and_then(|r| {
                        r.map_err(|_| "Slim Desktop swarm hub closed before answering.".to_string())
                    })?;
                // Sincroniza offset local em thread bloqueante depois que o host atualizou o quadro.
                let _ = tokio::task::spawn_blocking(move || {
                    let mut guard = lock(&tools);
                    let _ = guard.sync_after_rpc();
                })
                .await;
                res
            });
        }

        let tools = Arc::clone(&self.tools);
        Box::pin(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let mut guard = lock(&tools);
                guard.call(&name, &arguments)
            })
            .await
            .map_err(|e| format!("swarm tool task failed: {e}"))?;
            // Postagens ou leituras podem precisar atualizar painel/acordes na hora.
            crate::agent::wake();
            outcome
        })
    }
}

/// Constrói o servidor MCP `slim_swarm` in-process para um agente de swarm (`dir`, `@member`).
pub fn mcp_server(dir: PathBuf, member: &str) -> slim_cli::InProcessMcpServer {
    let tools_state = MemberTools::open(dir.clone(), member);
    let instructions = tools_state.instructions();
    let raw_tools = tools_state.tools();
    let specs = raw_tools
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    let name = v.get("name")?.as_str()?.to_string();
                    let description = v
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let input_schema = v
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({"type": "object"}));
                    let read_only_hint = name == "board_read";
                    Some(slim_cli::InProcessMcpToolSpec {
                        name,
                        description,
                        input_schema,
                        read_only_hint,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let handler: Arc<dyn slim_cli::InProcessMcpToolHandler> = Arc::new(InProcessSwarmHandler {
        dir,
        member: member.to_string(),
        tools: Arc::new(Mutex::new(tools_state)),
        instructions,
    });
    slim_cli::build_in_process_mcp_server(
        "slim_swarm",
        "The shared board of this Slim Desktop swarm",
        true,
        specs,
        handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_whose_caller_gave_up_is_not_handled() {
        let rpc = |name: &str| {
            let (reply, rx) = oneshot::channel();
            (
                SwarmRpc {
                    dir: PathBuf::from("/d"),
                    actor: name.to_string(),
                    args: Value::Null,
                    reply,
                },
                rx,
            )
        };
        let (kept, _waiting) = rpc("waits");
        let (dropped, gone) = rpc("gave-up");
        drop(gone);
        let left = still_wanted(vec![dropped, kept]);
        assert_eq!(
            left.iter().map(|r| r.actor.as_str()).collect::<Vec<_>>(),
            ["waits"]
        );
    }
}
