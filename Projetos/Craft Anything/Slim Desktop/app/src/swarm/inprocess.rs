//! Comunicação em processo entre os agentes do Swarm e o `Engine` no Slim Desktop.
//!
//! Substitui os antigos processos filhos `--swarm-mcp` e o polling de 100 ms em disco:
//! - Chamadas `team` vão por fila em memória (`tokio::sync::oneshot`) e acordam o app
//!   na hora via `crate::agent::wake()`.
//! - Chamadas `board_post` e `board_read` rodam direto no processo em memória + append no
//!   `board.jsonl`, acordando o app imediatamente após cada post.
//! - Quando não há bomba do app ativa (ex.: testes isolados / `--swarm-mcp` manual),
//!   o `MemberTools::team` cai no fallback de arquivo normalmente.

use super::board::{POST_MAX, RateLimit};
use super::engine::{Meta, ParsedAdd, int_arg, validate_bootstrap_channels, validate_steer_text};
use super::mcp::ToolHost;
use super::mentions::{self, COORDINATOR};
use super::roster::{Act, Roster, RosterError, Workspace};
use super::tools::MemberTools;
use super::worktree::{self, CreateSpec, Work};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;
use tokio::sync::oneshot;

const TEAM_ACTIONS: &str = "add, bootstrap, remove, land, steer, model, models, status, title, done, channels, channel_create, channel_archive, subscribe or unsubscribe";

/// Pedido de `team` enviado por um agente ao `Engine` do app em memória.
pub struct SwarmRpc {
    pub dir: PathBuf,
    pub actor: String,
    pub args: Value,
    pub reply: oneshot::Sender<Result<String, String>>,
}

/// Worktree planejado para pré-criação em background antes de `Engine::handle_inprocess`.
#[derive(Clone, Debug)]
pub struct PlannedWorktree {
    pub member: String,
    pub spec: CreateSpec,
}

/// Resultado pré-computado de `team land` (`snapshot` + `conflict_help`) fora da thread da UI.
pub struct PreparedLand {
    pub session_id: u64,
    pub snapshot: Result<super::worktree::Pending, String>,
    pub conflicts: Option<(Vec<String>, String)>,
}

/// RPC pronto para conclusão na thread principal após a preparação em background.
pub struct PreparedSwarmRpc {
    pub rpc: SwarmRpc,
    pub worktrees: HashMap<String, Result<Work, String>>,
    pub land: Option<PreparedLand>,
    pub project: PathBuf,
    pub swarm_dir: PathBuf,
}

/// Nota `[stale-base]` calculada em background após `land` para outro worktree em conflito.
pub struct StaleBaseNote {
    pub dir: PathBuf,
    pub text: String,
}

static PENDING_RPCS: LazyLock<Mutex<Vec<SwarmRpc>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static READY_RPCS: LazyLock<Mutex<Vec<PreparedSwarmRpc>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));
static INFLIGHT_WORKTREE_JOBS: AtomicUsize = AtomicUsize::new(0);
/// Swarms com um RPC de criação de worktree em andamento: RPCs seguintes do mesmo swarm esperam
/// em FIFO até este terminar e aplicar no `Roster` (evita TOCTOU e reordenação).
static INFLIGHT_SWARM_DIRS: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
static WORKTREE_DROP_ERRORS: LazyLock<Mutex<Vec<String>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));
static STALE_BASE_NOTES: LazyLock<Mutex<Vec<StaleBaseNote>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));
static SYNCED_CURSORS: LazyLock<Mutex<HashMap<(PathBuf, String), u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Indica se há pelo menos um `App` vivo drenando `PENDING_RPCS`.
static HUB_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn mark_hub_active() {
    HUB_ACTIVE.store(true, Ordering::Release);
}

use crate::util::lock_unpoisoned as lock;

pub fn has_pending_rpcs() -> bool {
    !lock(&PENDING_RPCS).is_empty() || !lock(&READY_RPCS).is_empty()
}

#[cfg(test)]
pub fn has_pending_rpcs_for(dirs: &[PathBuf]) -> bool {
    !dirs.is_empty()
        && (lock(&PENDING_RPCS)
            .iter()
            .any(|r| dirs.iter().any(|d| d == &r.dir))
            || lock(&READY_RPCS)
                .iter()
                .any(|p| dirs.iter().any(|d| d == &p.rpc.dir)))
}

pub fn has_worktree_drop_errors() -> bool {
    !lock(&WORKTREE_DROP_ERRORS).is_empty()
}

pub fn has_stale_base_notes() -> bool {
    !lock(&STALE_BASE_NOTES).is_empty()
}

pub fn take_stale_base_notes(only_dirs: Option<&[PathBuf]>) -> Vec<StaleBaseNote> {
    let mut guard = lock(&STALE_BASE_NOTES);
    let all = std::mem::take(&mut *guard);
    let Some(dirs) = only_dirs else {
        return all;
    };
    let mut matched = Vec::new();
    for note in all {
        if dirs.iter().any(|d| d == &note.dir) {
            matched.push(note);
        } else {
            guard.push(note);
        }
    }
    matched
}

pub fn has_inflight_worktrees() -> bool {
    INFLIGHT_WORKTREE_JOBS.load(Ordering::Acquire) > 0
}

pub fn is_swarm_prep_inflight(dir: &Path) -> bool {
    lock(&INFLIGHT_SWARM_DIRS).contains(dir)
}

pub fn finish_worktree_prep(dir: &Path) {
    lock(&INFLIGHT_SWARM_DIRS).remove(dir);
}

pub fn requeue_rpcs_front(mut deferred: Vec<SwarmRpc>) {
    if deferred.is_empty() {
        return;
    }
    let mut guard = lock(&PENDING_RPCS);
    deferred.append(&mut *guard);
    *guard = deferred;
}

pub fn take_worktree_drop_errors() -> Vec<String> {
    std::mem::take(&mut *lock(&WORKTREE_DROP_ERRORS))
}

pub fn spawn_worktree_snapshot(w: Work, message: String) {
    INFLIGHT_WORKTREE_JOBS.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(move || {
        struct SnapJobGuard;
        impl Drop for SnapJobGuard {
            fn drop(&mut self) {
                INFLIGHT_WORKTREE_JOBS.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _guard = SnapJobGuard;
        let _ = worktree::snapshot(&w, &message);
    });
}

pub fn spawn_worktree_removal(project: PathBuf, swarm_dir: PathBuf, w: Work, force_branch: bool) {
    INFLIGHT_WORKTREE_JOBS.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(move || {
        struct DropJobGuard;
        impl Drop for DropJobGuard {
            fn drop(&mut self) {
                INFLIGHT_WORKTREE_JOBS.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _guard = DropJobGuard;
        if let Err(err) = worktree::remove_with(&project, &swarm_dir, &w, force_branch) {
            lock(&WORKTREE_DROP_ERRORS).push(err);
            crate::agent::wake();
        }
    });
}

pub fn take_rpcs(only_dirs: Option<&[PathBuf]>) -> Vec<SwarmRpc> {
    mark_hub_active();
    let inflight = lock(&INFLIGHT_SWARM_DIRS).clone();
    let mut guard = lock(&PENDING_RPCS);
    let all = still_wanted(std::mem::take(&mut *guard));
    let mut matched = Vec::new();
    for rpc in all {
        let dir_ok = only_dirs.is_none_or(|dirs| dirs.iter().any(|d| d == &rpc.dir));
        if dir_ok && !inflight.contains(&rpc.dir) {
            matched.push(rpc);
        } else {
            guard.push(rpc);
        }
    }
    matched
}

pub fn take_ready_rpcs(only_dirs: Option<&[PathBuf]>) -> Vec<PreparedSwarmRpc> {
    mark_hub_active();
    let mut guard = lock(&READY_RPCS);
    let all = std::mem::take(&mut *guard);
    let Some(dirs) = only_dirs else {
        return all;
    };
    let mut matched = Vec::new();
    for prep in all {
        if dirs.iter().any(|d| d == &prep.rpc.dir) {
            matched.push(prep);
        } else {
            guard.push(prep);
        }
    }
    matched
}

#[cfg(test)]
pub(crate) fn enqueue_rpc_for_test(rpc: SwarmRpc) {
    lock(&PENDING_RPCS).push(rpc);
}

#[cfg(test)]
pub(crate) fn enqueue_ready_rpc_for_test(prep: PreparedSwarmRpc) {
    lock(&READY_RPCS).push(prep);
}

/// Planeja em memória os worktrees necessários para um RPC `add` ou `bootstrap`, retornando vazio
/// quando o pedido não cria pastas isoladas ou falhará na validação do `Engine`.
pub fn plan_rpc_worktrees(
    actor: &str,
    args: &Value,
    roster: &Roster,
    meta: &Meta,
    swarm_dir: &Path,
) -> Vec<PlannedWorktree> {
    if meta.stopped || meta.settling {
        return Vec::new();
    }
    let Some(action) = args.get("action").and_then(Value::as_str) else {
        return Vec::new();
    };
    let make_plan = |member: String, kind: Workspace| PlannedWorktree {
        spec: CreateSpec {
            dest: swarm_dir.join("work").join(&member),
            branch: worktree::branch_name(&meta.id, &member),
            kind,
        },
        member,
    };
    match action {
        "add" => {
            let base = args.get("name").and_then(Value::as_str).unwrap_or("");
            let brief = args.get("brief").and_then(Value::as_str).unwrap_or("");
            if brief.trim().is_empty() {
                return Vec::new();
            }
            let Ok(parsed) = ParsedAdd::parse(args, roster, actor, &[], &[]) else {
                return Vec::new();
            };
            if parsed.workspace == Workspace::Same
                || !parsed.with.is_empty()
                || !parsed.fork.is_empty()
            {
                return Vec::new();
            }
            let Ok(names) = parsed.names(roster, base) else {
                return Vec::new();
            };
            if roster
                .check_add(actor, &names, parsed.role, meta.max_members)
                .is_err()
            {
                return Vec::new();
            }
            names
                .into_iter()
                .map(|m| make_plan(m, parsed.workspace))
                .collect()
        }
        "bootstrap" => {
            if actor != COORDINATOR {
                return Vec::new();
            }
            let Some(members) = args
                .get("members")
                .and_then(Value::as_array)
                .filter(|m| !m.is_empty())
            else {
                return Vec::new();
            };
            let copies = |m: &Value| match m.get("n").and_then(int_arg).unwrap_or(0) as usize {
                0 => m
                    .get("tasks")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len)
                    .max(1),
                n => n,
            };
            let wanted = members
                .iter()
                .map(copies)
                .fold(0usize, usize::saturating_add);
            let free = meta.max_members.saturating_sub(roster.active().count());
            if wanted > free {
                return Vec::new();
            }
            let Ok(pending_channels) = validate_bootstrap_channels(args, roster) else {
                return Vec::new();
            };
            let mut pending_members: Vec<String> = Vec::new();
            let mut plans: Vec<PlannedWorktree> = Vec::new();
            for spec in members {
                let base = spec.get("name").and_then(Value::as_str).unwrap_or("");
                let brief = spec.get("brief").and_then(Value::as_str).unwrap_or("");
                if brief.trim().is_empty() {
                    return Vec::new();
                }
                let Ok(parsed) =
                    ParsedAdd::parse(spec, roster, actor, &pending_channels, &pending_members)
                else {
                    return Vec::new();
                };
                let Ok(names) = parsed.names(roster, base) else {
                    return Vec::new();
                };
                if roster
                    .check_add(actor, &names, parsed.role, meta.max_members)
                    .is_err()
                {
                    return Vec::new();
                }
                for name in names {
                    if pending_members.contains(&name)
                        || pending_members.iter().any(|prev| {
                            mentions::split_group(prev).is_some_and(|(stem, _)| stem == name)
                                || mentions::split_group(&name)
                                    .is_some_and(|(stem, _)| stem == prev)
                        })
                    {
                        return Vec::new();
                    }
                    pending_members.push(name.clone());
                    if parsed.workspace != Workspace::Same
                        && parsed.with.is_empty()
                        && parsed.fork.is_empty()
                    {
                        plans.push(make_plan(name, parsed.workspace));
                    }
                }
            }
            plans
        }
        _ => Vec::new(),
    }
}

struct InflightGuard {
    swarm_dir: Option<PathBuf>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.swarm_dir.take() {
            lock(&INFLIGHT_SWARM_DIRS).remove(&dir);
        }
        INFLIGHT_WORKTREE_JOBS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Cria os worktrees planejados fora da thread da UI (em paralelo via `worktree::create_batch`)
/// e devolve o RPC pronto em `READY_RPCS`, acordando o loop do app.
pub fn spawn_worktree_prep(
    rpc: SwarmRpc,
    project: PathBuf,
    swarm_dir: PathBuf,
    planned: Vec<PlannedWorktree>,
) {
    lock(&INFLIGHT_SWARM_DIRS).insert(rpc.dir.clone());
    INFLIGHT_WORKTREE_JOBS.fetch_add(1, Ordering::AcqRel);
    let tracked_dir = rpc.dir.clone();
    std::thread::spawn(move || {
        let mut _guard = InflightGuard {
            swarm_dir: Some(tracked_dir),
        };
        let specs: Vec<CreateSpec> = planned.iter().map(|p| p.spec.clone()).collect();
        let results = worktree::create_batch(&project, &specs);
        let mut worktrees = HashMap::with_capacity(planned.len());
        for (plan, res) in planned.into_iter().zip(results) {
            worktrees.insert(plan.member, res);
        }
        if rpc.reply.is_closed() {
            for w in worktrees.into_values().flatten() {
                let _ = worktree::remove_with(&project, &swarm_dir, &w, true);
            }
            return;
        }
        {
            let mut ready = lock(&READY_RPCS);
            ready.push(PreparedSwarmRpc {
                rpc,
                worktrees,
                land: None,
                project,
                swarm_dir,
            });
            // `finish_worktree_prep` na thread da UI libera `INFLIGHT_SWARM_DIRS` só depois
            // de `Engine::handle_inprocess` atualizar o `Roster`.
            _guard.swarm_dir = None;
        }
        drop(_guard);
        crate::agent::wake();
    });
}

/// Executa `worktree::snapshot` e `worktree::conflict_help` de `team land` fora da thread da UI
/// e devolve o resultado em `READY_RPCS` para revalidação e escrita de `Control::Land` no `Engine`.
pub fn spawn_land_prep(
    rpc: SwarmRpc,
    project: PathBuf,
    swarm_dir: PathBuf,
    member: String,
    session_id: u64,
    work: Work,
) {
    lock(&INFLIGHT_SWARM_DIRS).insert(rpc.dir.clone());
    INFLIGHT_WORKTREE_JOBS.fetch_add(1, Ordering::AcqRel);
    let tracked_dir = rpc.dir.clone();
    std::thread::spawn(move || {
        let mut _guard = InflightGuard {
            swarm_dir: Some(tracked_dir),
        };
        let snapshot = worktree::snapshot(&work, &format!("swarm: work of @{member}"));
        let conflicts = match &snapshot {
            Ok(p) if p.commits > 0 => worktree::conflict_help(&project, &work),
            _ => None,
        };
        if rpc.reply.is_closed() {
            return;
        }
        {
            let mut ready = lock(&READY_RPCS);
            ready.push(PreparedSwarmRpc {
                rpc,
                worktrees: HashMap::new(),
                land: Some(PreparedLand {
                    session_id,
                    snapshot,
                    conflicts,
                }),
                project,
                swarm_dir,
            });
            _guard.swarm_dir = None;
        }
        drop(_guard);
        crate::agent::wake();
    });
}

/// Verifica em background quais outros worktrees entraram em conflito após um `land` concluído,
/// enfileirando notas `[stale-base]` para o `swarm_pump` postar se o swarm continuar ativo.
pub fn spawn_stale_worktree_checks(
    swarm_dir: PathBuf,
    landed_name: String,
    landed_head: String,
    files_summary: String,
    targets: Vec<(String, PathBuf, Work)>,
) {
    INFLIGHT_WORKTREE_JOBS.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(move || {
        struct DropJobGuard;
        impl Drop for DropJobGuard {
            fn drop(&mut self) {
                INFLIGHT_WORKTREE_JOBS.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _guard = DropJobGuard;
        let mut notes = Vec::new();
        for (other, project, work) in targets {
            if let Some((conflict_files, cmd)) = worktree::conflict_help(&project, &work) {
                notes.push(StaleBaseNote {
                    dir: swarm_dir.clone(),
                    text: super::engine::format_stale_base_note(
                        &landed_name,
                        &landed_head,
                        &files_summary,
                        &other,
                        &conflict_files,
                        &cmd,
                    ),
                });
            }
        }
        if !notes.is_empty() {
            lock(&STALE_BASE_NOTES).extend(notes);
            crate::agent::wake();
        }
    });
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

/// Define exatamente o cursor em memória (usado por `cursors::save`, incluindo reset para 0).
pub fn set_member_cursor(dir: &Path, member: &str, cursor: u64) {
    lock(&SYNCED_CURSORS).insert((dir.to_path_buf(), member.to_string()), cursor);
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

fn hash_json_value<H: std::hash::Hasher>(h: &mut H, v: &serde_json::Value) {
    use std::hash::Hash;
    match v {
        serde_json::Value::Null => 0u8.hash(h),
        serde_json::Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        serde_json::Value::Number(n) => {
            2u8.hash(h);
            if let Some(u) = n.as_u64() {
                0u8.hash(h);
                u.hash(h);
            } else if let Some(i) = n.as_i64() {
                1u8.hash(h);
                i.hash(h);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(h);
                f.to_bits().hash(h);
            }
        }
        serde_json::Value::String(s) => {
            3u8.hash(h);
            s.hash(h);
        }
        serde_json::Value::Array(a) => {
            4u8.hash(h);
            a.len().hash(h);
            for item in a {
                hash_json_value(h, item);
            }
        }
        serde_json::Value::Object(m) => {
            5u8.hash(h);
            m.len().hash(h);
            for (k, val) in m {
                k.hash(h);
                hash_json_value(h, val);
            }
        }
    }
}

fn entry_hash(e: &super::board::Entry) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    e.n.hash(&mut h);
    e.from.hash(&mut h);
    e.at_ms.hash(&mut h);
    e.kind.hash(&mut h);
    e.text.hash(&mut h);
    e.mentions.hash(&mut h);
    e.channel.hash(&mut h);
    e.control.hash(&mut h);
    e.request_id.hash(&mut h);
    e.brief_for.hash(&mut h);
    match &e.data {
        None => 0u8.hash(&mut h),
        Some(v) => {
            1u8.hash(&mut h);
            hash_json_value(&mut h, v);
        }
    }
    h.finish()
}

static RESTART_EPOCHS: LazyLock<Mutex<HashMap<PathBuf, RestartState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cache compartilhado em memória de `board.jsonl` entre `MemberTools` no mesmo processo,
/// evitando N+1 leituras de disco e N+1 cópias completas de `Vec<Entry>` / `Roster`.
pub(super) struct SharedBoardCache {
    pub(super) offset: u64,
    pub(super) restarts: u64,
    pub(super) entries: Vec<super::board::Entry>,
    pub(super) roster: Roster,
    /// Espelho atualizado em memória pelo `Engine` (`record_swarm_entries` / `bump_swarm_epoch`)
    /// sem tocar `offset`/`entries`, permitindo validar RPCs `team` sem reler o disco.
    pub(super) live_roster: Roster,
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
            roster: Roster::default(),
            live_roster: Roster::default(),
        }))
    }))
}

/// Remove todos os caches globais em memória associados a um swarm encerrado/arquivado/apagado.
pub fn evict_swarm(dir: &Path) {
    clear_swarm_cursors(dir);
    lock(&RESTART_EPOCHS).remove(dir);
    lock(&SHARED_BOARDS).remove(dir);
    lock(&INFLIGHT_SWARM_DIRS).remove(dir);
    lock(&STALE_BASE_NOTES).retain(|n| n.dir != dir);
    lock(&PENDING_RPCS).retain(|r| r.dir != dir);
    let mut abandoned = Vec::new();
    {
        let mut ready = lock(&READY_RPCS);
        let all = std::mem::take(&mut *ready);
        for prep in all {
            if prep.rpc.dir == dir {
                abandoned.push(prep);
            } else {
                ready.push(prep);
            }
        }
    }
    for prep in abandoned {
        for (_, res) in prep.worktrees {
            if let Ok(w) = res {
                spawn_worktree_removal(prep.project.clone(), prep.swarm_dir.clone(), w, true);
            }
        }
    }
}

pub fn swarm_epoch(dir: &Path) -> u64 {
    lock(&RESTART_EPOCHS).get(dir).map_or(0, |s| s.epoch)
}

pub fn bump_swarm_epoch(dir: &Path) {
    {
        let mut map = lock(&RESTART_EPOCHS);
        let slot = map.entry(dir.to_path_buf()).or_default();
        slot.epoch = slot.epoch.saturating_add(1);
        slot.hashes.clear();
    }
    let shared = shared_board(dir);
    let mut cache = lock(&shared);
    cache.live_roster = Roster::default();
    cache.roster = Roster::default();
    cache.entries.clear();
    cache.offset = 0;
    cache.restarts = cache.restarts.wrapping_add(1);
}

pub fn record_swarm_entries(dir: &Path, start: usize, entries: &[super::board::Entry]) {
    {
        let mut map = lock(&RESTART_EPOCHS);
        let slot = map.entry(dir.to_path_buf()).or_default();
        slot.hashes.truncate(start);
        slot.hashes.extend(entries.iter().map(entry_hash));
    }
    let shared = shared_board(dir);
    let mut cache = lock(&shared);
    if start == 0 {
        cache.live_roster = Roster::default();
    }
    for e in entries {
        cache.live_roster.apply(e);
    }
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

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing `{key}`"))
}

fn check_add_in_memory(
    roster: &Roster,
    actor: &str,
    args: &Value,
    pending_channels: &[String],
    pending_members: &[String],
) -> Result<Vec<String>, String> {
    let name = str_arg(args, "name")?;
    let brief = str_arg(args, "brief")?;
    if brief.trim().is_empty() {
        return Err("the brief is empty; say what the member owns, what it must not touch and what done looks like".into());
    }
    if brief.len() > POST_MAX {
        return Err(format!(
            "the brief is too long ({} bytes, limit {POST_MAX}); put the details in a file and cite it",
            brief.len()
        ));
    }
    let parsed = ParsedAdd::parse(args, roster, actor, pending_channels, pending_members)?;
    let names = parsed.names(roster, name)?;
    roster
        .check_add(actor, &names, parsed.role, usize::MAX)
        .map_err(|e| match &e {
            RosterError::NameTaken(n) => format!("{e}; @{} is free", roster.fresh_name(n)),
            _ => e.to_string(),
        })?;
    Ok(names)
}

fn check_bootstrap_in_memory(roster: &Roster, actor: &str, args: &Value) -> Result<(), String> {
    if actor != COORDINATOR {
        return Err("only @coordinator may bootstrap a team in batch".into());
    }
    let pending_channels = validate_bootstrap_channels(args, roster)?;
    let members = args
        .get("members")
        .and_then(Value::as_array)
        .filter(|m| !m.is_empty())
        .ok_or("bootstrap needs a non-empty `members` list")?;
    let mut seen_names: Vec<String> = Vec::new();
    for spec in members {
        let names = check_add_in_memory(roster, actor, spec, &pending_channels, &seen_names)?;
        for n in names {
            if seen_names.contains(&n) {
                return Err(format!("duplicate member name @{n} in bootstrap"));
            }
            if seen_names.iter().any(|prev| {
                mentions::split_group(prev).is_some_and(|(stem, _)| stem == n)
                    || mentions::split_group(&n).is_some_and(|(stem, _)| stem == prev)
            }) {
                return Err(format!(
                    "member name @{n} conflicts with a group prefix already in this bootstrap"
                ));
            }
            seen_names.push(n);
        }
    }
    Ok(())
}

/// Valida um pedido `team` diretamente contra o `Roster` em memória do `SharedBoardCache`,
/// sem `spawn_blocking` nem leitura de disco quando o cache já está quente.
fn validate_team_against_roster(roster: &Roster, actor: &str, args: &Value) -> Result<(), String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("team needs `action`: {TEAM_ACTIONS}"))?;
    match roster.get(actor) {
        None => return Err(format!("@{actor} is not a member of this swarm")),
        Some(m) if m.removed => {
            return Err(
                "you were removed from this swarm and can no longer use its tools; end your turn"
                    .into(),
            );
        }
        Some(m) if !m.spec.role.can_use_team() => {
            return Err(format!(
                "@{actor} ({}) does not have access to the `team` tool",
                m.spec.role.word()
            ));
        }
        Some(_) => {}
    }
    let target = args.get("name").and_then(Value::as_str).unwrap_or(actor);
    let check = |act, who| roster.check(actor, act, who).map_err(|e| e.to_string());
    match action {
        "status" | "models" | "channels" => {}
        "channel_create" | "channel_archive" => {
            str_arg(args, "channel")?;
        }
        "subscribe" | "unsubscribe" => {
            str_arg(args, "channel")?;
            check(Act::Subscribe, target)?;
        }
        "add" => {
            check_add_in_memory(roster, actor, args, &[], &[])?;
        }
        "bootstrap" => check_bootstrap_in_memory(roster, actor, args)?,
        "remove" => check(Act::Remove, str_arg(args, "name")?)?,
        "model" => {
            str_arg(args, "model")?;
            check(Act::Model, target)?;
        }
        "land" => {
            if args.get("force").and_then(Value::as_bool).unwrap_or(false) && actor != COORDINATOR {
                return Err(
                    "only @coordinator may pass `force: true` to override a verifier failure"
                        .into(),
                );
            }
            check(Act::Land, target)?;
        }
        "steer" => {
            let target = str_arg(args, "name")?;
            validate_steer_text(str_arg(args, "text")?)?;
            check(Act::Steer, target)?;
        }
        "done" => {
            if actor != COORDINATOR {
                return Err("only @coordinator marks the work as done; tell @coordinator on the board that your part is finished".into());
            }
        }
        "title" => {
            if actor != COORDINATOR {
                return Err("only @coordinator names the swarm".into());
            }
            str_arg(args, "title")?;
        }
        other => return Err(format!("unknown action {other:?}; use {TEAM_ACTIONS}")),
    }
    Ok(())
}

/// Tenta validar em memória usando `SharedBoardCache` (`live_roster` / `roster`).
/// Retorna `None` apenas quando o cache ainda está frio (nenhuma entrada carregada ou ator ainda
/// não observado no espelho em memória), sinalizando um único refresh de aquecimento.
fn try_validate_team_cached(
    shared: &Arc<Mutex<SharedBoardCache>>,
    actor: &str,
    args: &Value,
) -> Option<Result<(), String>> {
    let cache = lock(shared);
    let roster = if cache.live_roster.head >= cache.roster.head {
        &cache.live_roster
    } else {
        &cache.roster
    };
    if roster.head == 0 || roster.get(actor).is_none() {
        return None;
    }
    Some(validate_team_against_roster(roster, actor, args))
}

struct InProcessSwarmHandler {
    dir: PathBuf,
    member: String,
    tools: Arc<Mutex<MemberTools>>,
    shared: Arc<Mutex<SharedBoardCache>>,
    team_rate: Arc<Mutex<RateLimit>>,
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
        if name == "team" && HUB_ACTIVE.load(Ordering::Acquire) {
            let dir = self.dir.clone();
            let actor = self.member.clone();
            let tools = Arc::clone(&self.tools);
            let shared = Arc::clone(&self.shared);
            let team_rate = Arc::clone(&self.team_rate);
            return Box::pin(async move {
                // Caminho quente: valida direto no `SharedBoardCache` em memória sem
                // `spawn_blocking` nem leitura de disco. Só aquece do disco se o cache estiver frio.
                match try_validate_team_cached(&shared, &actor, &arguments) {
                    Some(res) => res?,
                    None => {
                        let tools_sync = Arc::clone(&tools);
                        tokio::task::spawn_blocking(move || {
                            let mut guard = lock(&tools_sync);
                            guard.sync_after_rpc()
                        })
                        .await
                        .map_err(|e| format!("swarm validation task failed: {e}"))??;
                        let cache = lock(&shared);
                        let roster = if cache.live_roster.head >= cache.roster.head {
                            &cache.live_roster
                        } else {
                            &cache.roster
                        };
                        validate_team_against_roster(roster, &actor, &arguments)?;
                    }
                }
                let action = arguments
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !matches!(action, "status" | "models" | "channels")
                    && !lock(&team_rate).allow(Instant::now())
                {
                    return Err(
                        "too many team changes in a row; slow down and retry in a few seconds"
                            .into(),
                    );
                }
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
                tokio::time::timeout(super::tools::REQUEST_TIMEOUT, rx)
                    .await
                    .map_err(|_| {
                        "Slim Desktop did not answer in time (is it open?). Try again in a moment."
                            .to_string()
                    })
                    .and_then(|r| {
                        r.map_err(|_| "Slim Desktop swarm hub closed before answering.".to_string())
                    })?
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
    let shared = shared_board(&dir);
    let handler: Arc<dyn slim_cli::InProcessMcpToolHandler> = Arc::new(InProcessSwarmHandler {
        dir,
        member: member.to_string(),
        tools: Arc::new(Mutex::new(tools_state)),
        shared,
        team_rate: Arc::new(Mutex::new(RateLimit::default())),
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

    #[test]
    fn live_roster_in_shared_board_cache_validates_team_calls_without_disk_refresh() {
        let dir = crate::util::TestDir::new("inproc-live-roster");
        let swarm_dir = dir.path();
        let coord = super::super::roster::MemberSpec {
            name: COORDINATOR.into(),
            role: super::super::roster::Role::Coordinator,
            role_line: String::new(),
            session_id: 1,
            agent: crate::agent::AgentKind::Mock,
            model: String::new(),
            created_by: super::super::roster::APP.into(),
            workspace: Workspace::Same,
            readonly: false,
            with: String::new(),
            channels: Vec::new(),
        };
        let mut e1 = super::super::board::Entry::control(
            super::super::roster::APP,
            super::super::roster::Control::Add { member: coord },
        );
        e1.n = 1;
        let worker = super::super::roster::MemberSpec {
            name: "api".into(),
            role: super::super::roster::Role::Worker,
            role_line: String::new(),
            session_id: 2,
            agent: crate::agent::AgentKind::Mock,
            model: String::new(),
            created_by: COORDINATOR.into(),
            workspace: Workspace::Copy,
            readonly: false,
            with: String::new(),
            channels: Vec::new(),
        };
        let mut e2 = super::super::board::Entry::control(
            super::super::roster::APP,
            super::super::roster::Control::Add { member: worker },
        );
        e2.n = 2;

        // Nenhum `board.jsonl` existe em disco; `record_swarm_entries` alimenta `live_roster`.
        record_swarm_entries(swarm_dir, 0, &[e1, e2]);
        let shared = shared_board(swarm_dir);

        assert_eq!(
            try_validate_team_cached(
                &shared,
                COORDINATOR,
                &serde_json::json!({"action": "status"})
            ),
            Some(Ok(()))
        );
        assert!(
            try_validate_team_cached(&shared, "api", &serde_json::json!({"action": "done"}))
                .unwrap()
                .unwrap_err()
                .contains("only @coordinator")
        );

        // Remoção registrada em memória bloqueia chamadas imediatamente sem ler disco.
        let mut e3 = super::super::board::Entry::control(
            super::super::roster::APP,
            super::super::roster::Control::Remove { name: "api".into() },
        );
        e3.n = 3;
        record_swarm_entries(swarm_dir, 2, &[e3]);
        assert!(
            try_validate_team_cached(&shared, "api", &serde_json::json!({"action": "status"}))
                .unwrap()
                .unwrap_err()
                .contains("removed from this swarm")
        );

        // `bump_swarm_epoch` limpa o espelho para que um quadro reiniciado não use estado velho.
        bump_swarm_epoch(swarm_dir);
        assert!(
            try_validate_team_cached(
                &shared,
                COORDINATOR,
                &serde_json::json!({"action": "status"})
            )
            .is_none()
        );
        evict_swarm(swarm_dir);
    }

    #[test]
    fn plan_rpc_worktrees_extracts_bootstrap_and_group_copies_and_skips_same_or_invalid() {
        let mut roster = Roster::default();
        let mut e1 = super::super::board::Entry::control(
            super::super::roster::APP,
            super::super::roster::Control::Add {
                member: super::super::roster::MemberSpec {
                    name: COORDINATOR.into(),
                    role: super::super::roster::Role::Coordinator,
                    role_line: String::new(),
                    session_id: 1,
                    agent: crate::agent::AgentKind::Mock,
                    model: String::new(),
                    created_by: super::super::roster::APP.into(),
                    workspace: Workspace::Same,
                    readonly: false,
                    with: String::new(),
                    channels: Vec::new(),
                },
            },
        );
        e1.n = 1;
        roster.apply(&e1);

        let meta = Meta {
            id: "s1".into(),
            project_id: 1,
            created_ms: 1,
            stopped: false,
            max_members: 6,
            stop_reason: String::new(),
            budget_tokens: 0,
            tokens_at_stop: 0,
            settling: false,
        };
        let swarm_dir = Path::new("/tmp/swarms/s1");

        let boot = serde_json::json!({
            "action": "bootstrap",
            "members": [
                {"name": "api", "workspace": "copy", "brief": "Build API"},
                {"name": "ui", "workspace": "clone", "brief": "Build UI"},
                {"name": "check", "role": "verifier", "with": "api", "brief": "Check API"},
                {"name": "worker", "n": 2, "workspace": "copy", "brief": "Parallel work"}
            ]
        });
        let plans = plan_rpc_worktrees(COORDINATOR, &boot, &roster, &meta, swarm_dir);
        let names: Vec<(&str, Workspace)> = plans
            .iter()
            .map(|p| (p.member.as_str(), p.spec.kind))
            .collect();
        assert_eq!(
            names,
            vec![
                ("api", Workspace::Copy),
                ("ui", Workspace::Clone),
                ("worker-1", Workspace::Copy),
                ("worker-2", Workspace::Copy),
            ]
        );
        assert_eq!(plans[0].spec.dest, swarm_dir.join("work/api"));
        assert_eq!(plans[0].spec.branch, "swarm/s1/api");

        // Pedido que excede `max_members` não pré-cria worktrees.
        let too_many = serde_json::json!({
            "action": "bootstrap",
            "members": [
                {"name": "w", "n": 6, "workspace": "copy", "brief": "Too many"}
            ]
        });
        assert!(plan_rpc_worktrees(COORDINATOR, &too_many, &roster, &meta, swarm_dir).is_empty());

        // Swarm parado não pré-cria worktrees.
        let stopped_meta = Meta {
            stopped: true,
            ..meta
        };
        assert!(
            plan_rpc_worktrees(COORDINATOR, &boot, &roster, &stopped_meta, swarm_dir).is_empty()
        );
    }

    #[test]
    fn bump_swarm_epoch_clears_cached_roster_entries_and_offset() {
        let dir = crate::util::TestDir::new("swarm-bump-epoch");
        let shared = shared_board(dir.path());
        {
            let mut cache = lock(&shared);
            let mut e = super::super::board::Entry::post(COORDINATOR, "hi", Vec::new());
            e.n = 1;
            cache.roster.apply(&e);
            cache.live_roster.apply(&e);
            cache.entries.push(e);
            cache.offset = 42;
        }
        bump_swarm_epoch(dir.path());
        {
            let cache = lock(&shared);
            assert_eq!(cache.live_roster.head, 0);
            assert_eq!(cache.roster.head, 0);
            assert!(cache.entries.is_empty());
            assert_eq!(cache.offset, 0);
        }
        evict_swarm(dir.path());
    }

    #[test]
    fn evict_swarm_drains_pending_ready_and_inflight_for_target_dir_only() {
        let a = crate::util::TestDir::new("swarm-evict-a");
        let b = crate::util::TestDir::new("swarm-evict-b");
        let make_rpc = |dir: &Path| {
            let (reply, _rx) = tokio::sync::oneshot::channel();
            SwarmRpc {
                dir: dir.to_path_buf(),
                actor: COORDINATOR.to_string(),
                args: serde_json::json!({"action": "status"}),
                reply,
            }
        };
        lock(&PENDING_RPCS).push(make_rpc(a.path()));
        lock(&PENDING_RPCS).push(make_rpc(b.path()));
        lock(&READY_RPCS).push(PreparedSwarmRpc {
            rpc: make_rpc(a.path()),
            worktrees: HashMap::new(),
            land: None,
            project: a.path().to_path_buf(),
            swarm_dir: a.path().to_path_buf(),
        });
        lock(&READY_RPCS).push(PreparedSwarmRpc {
            rpc: make_rpc(b.path()),
            worktrees: HashMap::new(),
            land: None,
            project: b.path().to_path_buf(),
            swarm_dir: b.path().to_path_buf(),
        });
        lock(&INFLIGHT_SWARM_DIRS).insert(a.path().to_path_buf());
        lock(&INFLIGHT_SWARM_DIRS).insert(b.path().to_path_buf());

        evict_swarm(a.path());

        assert!(lock(&PENDING_RPCS).iter().all(|r| r.dir != a.path()));
        assert!(lock(&PENDING_RPCS).iter().any(|r| r.dir == b.path()));
        assert!(lock(&READY_RPCS).iter().all(|p| p.rpc.dir != a.path()));
        assert!(lock(&READY_RPCS).iter().any(|p| p.rpc.dir == b.path()));
        assert!(!lock(&INFLIGHT_SWARM_DIRS).contains(a.path()));
        assert!(lock(&INFLIGHT_SWARM_DIRS).contains(b.path()));

        evict_swarm(b.path());
    }

    #[test]
    fn drop_errors_and_stale_base_notes_helpers_respect_dir_scoping() {
        let a = crate::util::TestDir::new("inproc-stale-a");
        let b = crate::util::TestDir::new("inproc-stale-b");
        lock(&WORKTREE_DROP_ERRORS).push("drop err".into());
        assert!(has_worktree_drop_errors());
        assert_eq!(take_worktree_drop_errors(), vec!["drop err".to_string()]);
        assert!(!has_worktree_drop_errors());

        lock(&STALE_BASE_NOTES).push(StaleBaseNote {
            dir: a.path().to_path_buf(),
            text: "note-a".into(),
        });
        lock(&STALE_BASE_NOTES).push(StaleBaseNote {
            dir: b.path().to_path_buf(),
            text: "note-b".into(),
        });
        assert!(has_stale_base_notes());
        let taken_a = take_stale_base_notes(Some(std::slice::from_ref(&a.path().to_path_buf())));
        assert_eq!(taken_a.len(), 1);
        assert_eq!(taken_a[0].text, "note-a");
        assert!(has_stale_base_notes());

        evict_swarm(b.path());
        assert!(
            take_stale_base_notes(Some(std::slice::from_ref(&b.path().to_path_buf()))).is_empty()
        );
    }
}
