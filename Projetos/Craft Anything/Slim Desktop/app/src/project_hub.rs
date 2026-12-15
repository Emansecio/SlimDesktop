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
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use slim_cli::{CodeIntelligenceHandle, LspPoolHandle, McpHandle};

const DESKTOP_LSP_MAX_SERVERS_FLOOR: usize = 8;
const MIN_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

struct InflightSlot {
    done: Mutex<bool>,
    cv: Condvar,
}

impl InflightSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn notify(&self) {
        let mut done = lock(&self.done);
        *done = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut done = lock(&self.done);
        while !*done {
            done = self.cv.wait(done).unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct NotifyOnDrop(Arc<InflightSlot>);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        self.0.notify();
    }
}

struct LspHubEntry {
    config_stamp: u64,
    trust_epoch: u64,
    build_gen: u64,
    handle: Option<CodeIntelligenceHandle>,
}

struct McpHubEntry {
    stamp: u64,
    trust_epoch: u64,
    build_gen: u64,
    handle: Option<McpHandle>,
}

#[derive(Default)]
struct LspHubState {
    pool_gen: u64,
    build_seq: u64,
    shutting_down: bool,
    lsp_pool: Option<LspPoolHandle>,
    pool_building: Option<Arc<InflightSlot>>,
    lsp_by_cwd: HashMap<PathBuf, LspHubEntry>,
    inflight: HashMap<PathBuf, Arc<InflightSlot>>,
}

#[derive(Default)]
struct McpHubState {
    mcp_gen: u64,
    build_seq: u64,
    shutting_down: bool,
    by_cwd: HashMap<PathBuf, McpHubEntry>,
    inflight: HashMap<PathBuf, Arc<InflightSlot>>,
}

struct ProjectServiceHub {
    lsp: Mutex<LspHubState>,
    mcp: Mutex<McpHubState>,
}

struct PoolBuildGuard<'a> {
    hub: &'a ProjectServiceHub,
    slot: Arc<InflightSlot>,
    armed: bool,
}

impl Drop for PoolBuildGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = lock(&self.hub.lsp);
            state.pool_building = None;
            drop(state);
            self.slot.notify();
        }
    }
}

struct LspInflightGuard<'a> {
    hub: &'a ProjectServiceHub,
    key: PathBuf,
    slot: Arc<InflightSlot>,
    armed: bool,
}

impl Drop for LspInflightGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = lock(&self.hub.lsp);
            state.inflight.remove(&self.key);
            drop(state);
            self.slot.notify();
        }
    }
}

impl ProjectServiceHub {
    fn new() -> Self {
        Self {
            lsp: Mutex::new(LspHubState::default()),
            mcp: Mutex::new(McpHubState::default()),
        }
    }

    fn ensure_lsp_pool_and_claim(
        &self,
        key: &Path,
        config_stamp: u64,
        trust_epoch: u64,
    ) -> Result<(u64, u64, LspPoolHandle, Arc<InflightSlot>), Option<CodeIntelligenceHandle>> {
        loop {
            enum Action {
                Wait(Arc<InflightSlot>),
                BuildPool(Arc<InflightSlot>),
                Ready(u64, u64, LspPoolHandle, Arc<InflightSlot>),
            }

            let action = {
                let mut state = lock(&self.lsp);
                if state.shutting_down {
                    return Err(None);
                }
                if let Some(entry) = state.lsp_by_cwd.get(key)
                    && entry.config_stamp == config_stamp
                    && entry.trust_epoch == trust_epoch
                {
                    return Err(entry.handle.clone());
                }
                if let Some(wait_slot) = state.inflight.get(key).cloned() {
                    Action::Wait(wait_slot)
                } else if let Some(pool) = state.lsp_pool.clone() {
                    state.build_seq = state.build_seq.wrapping_add(1);
                    let build_gen = state.build_seq;
                    let slot = InflightSlot::new();
                    state.inflight.insert(key.to_path_buf(), Arc::clone(&slot));
                    Action::Ready(state.pool_gen, build_gen, pool, slot)
                } else if let Some(pool_wait) = state.pool_building.clone() {
                    Action::Wait(pool_wait)
                } else {
                    let slot = InflightSlot::new();
                    state.pool_building = Some(Arc::clone(&slot));
                    Action::BuildPool(slot)
                }
            };

            match action {
                Action::Wait(slot) => slot.wait(),
                Action::BuildPool(slot) => {
                    let mut guard = PoolBuildGuard {
                        hub: self,
                        slot: Arc::clone(&slot),
                        armed: true,
                    };
                    let built = slim_cli::build_shared_lsp_pool(DESKTOP_LSP_MAX_SERVERS_FLOOR);
                    let _notify = NotifyOnDrop(Arc::clone(&slot));
                    let orphan = {
                        let mut state = lock(&self.lsp);
                        state.pool_building = None;
                        guard.armed = false;
                        if state.shutting_down || state.lsp_pool.is_some() {
                            Some(built)
                        } else {
                            state.lsp_pool = Some(built);
                            None
                        }
                    };
                    if let Some(orphan) = orphan {
                        slim_cli::shutdown_handles_blocking(
                            Vec::new(),
                            Some(orphan),
                            MIN_SHUTDOWN_GRACE,
                        );
                    }
                }
                Action::Ready(pool_gen, build_gen, pool, slot) => {
                    return Ok((pool_gen, build_gen, pool, slot));
                }
            }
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
            let (pool_gen, build_gen, pool, slot) =
                match self.ensure_lsp_pool_and_claim(&key, config_stamp, trust_epoch) {
                    Ok(claimed) => claimed,
                    Err(cached_or_shutdown) => return cached_or_shutdown,
                };
            let mut guard = LspInflightGuard {
                hub: self,
                key: key.clone(),
                slot: Arc::clone(&slot),
                armed: true,
            };
            let fresh = slim_cli::build_project_code_intelligence_with_pool(&key, false, &pool);
            let mut state = lock(&self.lsp);
            state.inflight.remove(&key);
            guard.armed = false;
            drop(pool);
            slot.notify();
            // Se `shutdown_all` rodou enquanto construíamos fora do lock,
            // descarte `fresh`; se estiver encerrando no momento, não recrie.
            if state.shutting_down {
                return None;
            }
            if state.pool_gen != pool_gen {
                continue;
            }
            if let Some(existing) = state.lsp_by_cwd.get(&key)
                && (existing.build_gen > build_gen
                    || existing.trust_epoch > trust_epoch
                    || (existing.trust_epoch == trust_epoch
                        && existing.config_stamp == config_stamp))
            {
                return existing.handle.clone();
            }
            // Substituir o manager leve não derruba nem vaza processos: todos
            // compartilham `pool`, que reaproveita servidores com mesma PoolKey
            // e encerra os obsoletos graciosamente por idle timeout ou shutdown.
            state.lsp_by_cwd.insert(
                key,
                LspHubEntry {
                    config_stamp,
                    trust_epoch,
                    build_gen,
                    handle: fresh.clone(),
                },
            );
            return fresh;
        }
    }

    fn shutdown_all(&self, deadline: Instant) {
        let (mcp_waits, mcps): (Vec<Arc<InflightSlot>>, Vec<McpHandle>) = {
            let mut state = lock(&self.mcp);
            state.shutting_down = true;
            state.mcp_gen = state.mcp_gen.wrapping_add(1);
            let waits = state.inflight.values().cloned().collect();
            let drained = state.by_cwd.drain().filter_map(|(_, e)| e.handle).collect();
            (waits, drained)
        };
        let (pool_wait, lsp_waits, lsp_pool): (
            Option<Arc<InflightSlot>>,
            Vec<Arc<InflightSlot>>,
            Option<LspPoolHandle>,
        ) = {
            let mut state = lock(&self.lsp);
            state.shutting_down = true;
            state.pool_gen = state.pool_gen.wrapping_add(1);
            state.lsp_by_cwd.clear();
            let pool_wait = state.pool_building.clone();
            let waits = state.inflight.values().cloned().collect();
            (pool_wait, waits, state.lsp_pool.take())
        };
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(MIN_SHUTDOWN_GRACE);
        slim_cli::shutdown_handles_blocking(mcps, lsp_pool, left);
        if let Some(slot) = pool_wait {
            slot.wait();
        }
        for slot in lsp_waits {
            slot.wait();
        }
        for slot in mcp_waits {
            slot.wait();
        }
        let extra_mcps: Vec<McpHandle> = {
            let mut state = lock(&self.mcp);
            let drained = state.by_cwd.drain().filter_map(|(_, e)| e.handle).collect();
            state.shutting_down = false;
            drained
        };
        let extra_pool = {
            let mut state = lock(&self.lsp);
            state.lsp_by_cwd.clear();
            let pool = state.lsp_pool.take();
            state.shutting_down = false;
            pool
        };
        if !extra_mcps.is_empty() || extra_pool.is_some() {
            slim_cli::shutdown_handles_blocking(extra_mcps, extra_pool, MIN_SHUTDOWN_GRACE);
        }
    }

    fn shared_mcp(&self, cwd: &Path, config_stamp: u64, trust_epoch: u64) -> Option<McpHandle> {
        self.shared_mcp_with_ops(
            cwd,
            config_stamp,
            trust_epoch,
            |key| slim_cli::build_project_mcp_handle(key, false, None),
            |handle, key| slim_cli::reconcile_project_mcp_handle(handle, key, false, None),
        )
    }

    fn shared_mcp_with_ops(
        &self,
        cwd: &Path,
        config_stamp: u64,
        trust_epoch: u64,
        build_fn: impl Fn(&Path) -> Result<Option<McpHandle>, String>,
        reconcile_fn: impl Fn(&McpHandle, &Path) -> Result<(), String>,
    ) -> Option<McpHandle> {
        let key = canonical_path_or_self(cwd);
        loop {
            let (mcp_gen, build_gen, existing_to_reconcile, slot) = {
                let mut state = lock(&self.mcp);
                if state.shutting_down {
                    return None;
                }
                if let Some(wait_slot) = state.inflight.get(&key).cloned() {
                    drop(state);
                    wait_slot.wait();
                    continue;
                }
                if let Some(entry) = state.by_cwd.get(&key) {
                    if entry.stamp == config_stamp && entry.trust_epoch == trust_epoch {
                        return entry.handle.clone();
                    }
                    let existing_handle = entry.handle.clone();
                    state.build_seq = state.build_seq.wrapping_add(1);
                    let build_gen = state.build_seq;
                    let slot = InflightSlot::new();
                    state.inflight.insert(key.clone(), Arc::clone(&slot));
                    (state.mcp_gen, build_gen, existing_handle, slot)
                } else {
                    state.build_seq = state.build_seq.wrapping_add(1);
                    let build_gen = state.build_seq;
                    let slot = InflightSlot::new();
                    state.inflight.insert(key.clone(), Arc::clone(&slot));
                    (state.mcp_gen, build_gen, None, slot)
                }
            };
            let mut guard = McpInflightGuard {
                hub: self,
                key: key.clone(),
                slot: Arc::clone(&slot),
                armed: true,
            };

            if let Some(handle) = existing_to_reconcile {
                let reconciled = reconcile_fn(&handle, &key);
                let _notify = NotifyOnDrop(Arc::clone(&slot));
                let (stale, shutting_down, drop_failed) = {
                    let mut state = lock(&self.mcp);
                    state.inflight.remove(&key);
                    guard.armed = false;
                    if state.shutting_down || state.mcp_gen != mcp_gen {
                        (true, state.shutting_down, false)
                    } else if reconciled.is_ok() {
                        if let Some(entry) = state.by_cwd.get_mut(&key)
                            && entry.build_gen <= build_gen
                        {
                            entry.stamp = config_stamp;
                            entry.trust_epoch = trust_epoch;
                            entry.build_gen = build_gen;
                        }
                        (false, false, false)
                    } else {
                        state.by_cwd.remove(&key);
                        (false, false, true)
                    }
                };
                if stale || drop_failed {
                    slim_cli::shutdown_handles_blocking(vec![handle], None, MIN_SHUTDOWN_GRACE);
                    if shutting_down {
                        return None;
                    }
                    continue;
                }
                return Some(handle);
            }

            let built = build_fn(&key);
            let _notify = NotifyOnDrop(Arc::clone(&slot));
            let mut orphan = None;
            let (shutting_down, retry, out) = {
                let mut state = lock(&self.mcp);
                state.inflight.remove(&key);
                guard.armed = false;
                match built {
                    Ok(maybe_handle) => {
                        if state.shutting_down || state.mcp_gen != mcp_gen {
                            orphan = maybe_handle;
                            (state.shutting_down, !state.shutting_down, None)
                        } else {
                            let existing_newer = state
                                .by_cwd
                                .get(&key)
                                .is_some_and(|e| e.build_gen > build_gen);
                            if existing_newer {
                                orphan = maybe_handle;
                                (
                                    false,
                                    false,
                                    state.by_cwd.get(&key).and_then(|e| e.handle.clone()),
                                )
                            } else {
                                state.by_cwd.insert(
                                    key.clone(),
                                    McpHubEntry {
                                        stamp: config_stamp,
                                        trust_epoch,
                                        build_gen,
                                        handle: maybe_handle.clone(),
                                    },
                                );
                                (false, false, maybe_handle)
                            }
                        }
                    }
                    Err(_) => (state.shutting_down, false, None),
                }
            };
            if let Some(orphan) = orphan {
                slim_cli::shutdown_handles_blocking(vec![orphan], None, MIN_SHUTDOWN_GRACE);
            }
            if shutting_down {
                return None;
            }
            if retry {
                continue;
            }
            return out;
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
    slot: Arc<InflightSlot>,
    armed: bool,
}

impl Drop for McpInflightGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = lock(&self.hub.mcp);
            state.inflight.remove(&self.key);
            drop(state);
            self.slot.notify();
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
/// uma única vez quando `config_stamp` ou `trust_epoch` mudam.
pub fn shared_mcp(cwd: &Path, config_stamp: u64, trust_epoch: u64) -> Option<McpHandle> {
    hub().shared_mcp(cwd, config_stamp, trust_epoch)
}

fn reconcile_one_dir(
    hub: &ProjectServiceHub,
    dir: PathBuf,
    stamp_for: &(dyn Fn(&Path) -> u64 + Sync),
    trust_epoch: u64,
) -> Option<PathBuf> {
    let (mcp_gen, build_gen, handle, slot) = loop {
        let mut state = lock(&hub.mcp);
        if state.shutting_down {
            return None;
        }
        if let Some(wait_slot) = state.inflight.get(&dir).cloned() {
            drop(state);
            wait_slot.wait();
            continue;
        }
        let entry = state.by_cwd.get(&dir)?;
        let Some(handle) = entry.handle.clone() else {
            // Limpa cache negativo para que o próximo `shared_mcp` reavalie.
            state.by_cwd.remove(&dir);
            return Some(dir);
        };
        state.build_seq = state.build_seq.wrapping_add(1);
        let build_gen = state.build_seq;
        let slot = InflightSlot::new();
        state.inflight.insert(dir.clone(), Arc::clone(&slot));
        break (state.mcp_gen, build_gen, handle, slot);
    };
    let mut guard = McpInflightGuard {
        hub,
        key: dir.clone(),
        slot: Arc::clone(&slot),
        armed: true,
    };
    let pre_stamp = stamp_for(&dir);
    let ok = slim_cli::reconcile_project_mcp_handle(&handle, &dir, false, None).is_ok();
    let _notify = NotifyOnDrop(Arc::clone(&slot));
    let (stale, drop_failed) = {
        let mut state = lock(&hub.mcp);
        state.inflight.remove(&dir);
        guard.armed = false;
        if state.shutting_down || state.mcp_gen != mcp_gen {
            (true, false)
        } else if ok {
            if let Some(entry) = state.by_cwd.get_mut(&dir)
                && entry.build_gen <= build_gen
            {
                entry.stamp = pre_stamp;
                entry.trust_epoch = trust_epoch;
                entry.build_gen = build_gen;
            }
            (false, false)
        } else {
            state.by_cwd.remove(&dir);
            (false, true)
        }
    };
    if stale || drop_failed {
        slim_cli::shutdown_handles_blocking(vec![handle], None, MIN_SHUTDOWN_GRACE);
        None
    } else {
        Some(dir)
    }
}

/// Reconcilia o(s) `McpHandle`(s) compartilhado(s) uma única vez após alteração
/// em `slim.toml` ou confiança do projeto, evitando N reconciliações paralelas.
/// Devolve o conjunto de diretórios canônicos realmente reconciliados no hub.
pub fn reconcile_mcp(
    cwd: Option<&Path>,
    stamp_for: impl Fn(&Path) -> u64 + Sync,
    trust_epoch: u64,
) -> HashSet<PathBuf> {
    let hub = hub();
    let filter = cwd.map(canonical_path_or_self);
    let dirs: Vec<PathBuf> = {
        let state = lock(&hub.mcp);
        if state.shutting_down {
            return HashSet::new();
        }
        state
            .by_cwd
            .keys()
            .filter(|k| filter.as_ref().is_none_or(|f| f == *k))
            .cloned()
            .collect()
    };
    if dirs.len() <= 1 {
        return dirs
            .into_iter()
            .filter_map(|dir| reconcile_one_dir(hub, dir, &stamp_for, trust_epoch))
            .collect();
    }
    let stamp_ref: &(dyn Fn(&Path) -> u64 + Sync) = &stamp_for;
    std::thread::scope(|scope| {
        let handles: Vec<_> = dirs
            .into_iter()
            .map(|dir| scope.spawn(move || reconcile_one_dir(hub, dir, stamp_ref, trust_epoch)))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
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

    #[test]
    fn shared_mcp_caches_negative_results_tracks_trust_epoch_and_respects_shutdown() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let hub = Arc::new(ProjectServiceHub::new());
        let ws = crate::util::TestDir::new("hub-mcp");
        let builds = AtomicUsize::new(0);

        // `Ok(None)` is cached cleanly across repeated calls with same `(stamp, trust_epoch)`.
        for _ in 0..3 {
            assert!(
                hub.shared_mcp_with_ops(
                    &ws,
                    1,
                    1,
                    |_| {
                        builds.fetch_add(1, Ordering::Relaxed);
                        Ok(None)
                    },
                    |_, _| Ok(()),
                )
                .is_none()
            );
        }
        assert_eq!(builds.load(Ordering::Relaxed), 1, "Ok(None) must be cached");
        {
            let state = lock(&hub.mcp);
            let key = canonical_path_or_self(&ws);
            let entry = state.by_cwd.get(&key).expect("negative entry cached");
            assert!(entry.handle.is_none());
            assert_eq!(entry.stamp, 1);
            assert_eq!(entry.trust_epoch, 1);
        }

        // Bumping trust_epoch invalidates and updates the entry even with identical `config_stamp`.
        assert!(
            hub.shared_mcp_with_ops(
                &ws,
                1,
                2,
                |_| {
                    builds.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
                |_, _| Ok(()),
            )
            .is_none()
        );
        assert_eq!(builds.load(Ordering::Relaxed), 2);
        {
            let state = lock(&hub.mcp);
            let key = canonical_path_or_self(&ws);
            let entry = state.by_cwd.get(&key).unwrap();
            assert_eq!(entry.trust_epoch, 2);
            assert!(entry.build_gen >= 2);
        }

        // Transient build error must not poison cache.
        assert!(
            hub.shared_mcp_with_ops(
                &ws,
                1,
                3,
                |_| Err("transient error".to_owned()),
                |_, _| Ok(()),
            )
            .is_none()
        );
        assert_eq!(
            lock(&hub.mcp).by_cwd[&canonical_path_or_self(&ws)].trust_epoch,
            2
        );

        // Setting shutting_down rejects new builds immediately without inserting entries.
        lock(&hub.mcp).shutting_down = true;
        assert!(
            hub.shared_mcp_with_ops(&ws, 999, 9, |_| Ok(None), |_, _| Ok(()))
                .is_none()
        );
        assert_eq!(
            lock(&hub.mcp).by_cwd[&canonical_path_or_self(&ws)].trust_epoch,
            2
        );
        lock(&hub.mcp).shutting_down = false;

        lock(&hub.lsp).shutting_down = true;
        assert!(hub.shared_code_intelligence(&ws, 999, 9).is_none());
        lock(&hub.lsp).shutting_down = false;

        hub.shutdown_all(Instant::now() + Duration::from_secs(2));
    }

    #[test]
    fn lsp_build_gen_rejects_older_stale_entry_overwrite() {
        let hub = ProjectServiceHub::new();
        let ws = crate::util::TestDir::new("hub-build-gen");
        let key = canonical_path_or_self(&ws);

        let h_new = hub
            .shared_code_intelligence(&ws, 10, 1)
            .expect("initial handle");
        {
            let mut state = lock(&hub.lsp);
            state.build_seq = 10;
            state.lsp_by_cwd.get_mut(&key).unwrap().build_gen = 100;
        }
        // `build_seq` advances to 11 (< 100), so `existing.build_gen > build_gen`
        // rejects overwriting the newer entry and keeps `h_new`.
        let h_next = hub
            .shared_code_intelligence(&ws, 20, 1)
            .expect("newer existing handle preserved");
        assert_eq!(h_new, h_next);
        {
            let state = lock(&hub.lsp);
            let entry = &state.lsp_by_cwd[&key];
            assert_eq!(entry.build_gen, 100);
            assert_eq!(entry.config_stamp, 10);
        }
        hub.shutdown_all(Instant::now() + Duration::from_secs(2));
    }

    #[test]
    fn shutdown_all_waits_for_orphan_mcp_shutdown_to_complete() {
        use std::collections::BTreeMap;
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::task::{Poll, Waker};

        struct BlockingEndConn {
            end_started: Arc<(Mutex<bool>, Condvar)>,
            allow_end: Arc<AtomicBool>,
            waker: Arc<Mutex<Option<Waker>>>,
            end_finished: Arc<AtomicBool>,
        }

        impl slim_core::mcp::McpConnection for BlockingEndConn {
            fn request<'life0, 'life1, 'async_trait>(
                &'life0 self,
                _method: &'life1 str,
                _params: serde_json::Value,
            ) -> Pin<
                Box<
                    dyn Future<Output = Result<serde_json::Value, slim_core::mcp::McpError>>
                        + Send
                        + 'async_trait,
                >,
            >
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(serde_json::json!({})) })
            }

            fn notify<'life0, 'life1, 'async_trait>(
                &'life0 self,
                _method: &'life1 str,
                _params: serde_json::Value,
            ) -> Pin<Box<dyn Future<Output = ()> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async {})
            }

            fn is_closed(&self) -> bool {
                false
            }

            fn end_session<'life0, 'async_trait>(
                &'life0 self,
            ) -> Pin<Box<dyn Future<Output = ()> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                let end_started = Arc::clone(&self.end_started);
                let allow_end = Arc::clone(&self.allow_end);
                let waker_slot = Arc::clone(&self.waker);
                let end_finished = Arc::clone(&self.end_finished);
                Box::pin(async move {
                    {
                        let mut started = lock(&end_started.0);
                        *started = true;
                        end_started.1.notify_all();
                    }
                    std::future::poll_fn(move |cx| {
                        if allow_end.load(Ordering::Acquire) {
                            Poll::Ready(())
                        } else {
                            *lock(&waker_slot) = Some(cx.waker().clone());
                            if allow_end.load(Ordering::Acquire) {
                                Poll::Ready(())
                            } else {
                                Poll::Pending
                            }
                        }
                    })
                    .await;
                    end_finished.store(true, Ordering::Release);
                })
            }
        }

        let hub = Arc::new(ProjectServiceHub::new());
        let ws = crate::util::TestDir::new("hub-shutdown-orphan");
        let build_entered = Arc::new((Mutex::new(false), Condvar::new()));
        let allow_build = Arc::new((Mutex::new(false), Condvar::new()));
        let end_started = Arc::new((Mutex::new(false), Condvar::new()));
        let allow_end = Arc::new(AtomicBool::new(false));
        let end_waker: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
        let end_finished = Arc::new(AtomicBool::new(false));

        let build_thread = {
            let hub = Arc::clone(&hub);
            let p = ws.path().to_path_buf();
            let build_entered = Arc::clone(&build_entered);
            let allow_build = Arc::clone(&allow_build);
            let end_started = Arc::clone(&end_started);
            let allow_end = Arc::clone(&allow_end);
            let end_waker = Arc::clone(&end_waker);
            let end_finished = Arc::clone(&end_finished);
            std::thread::spawn(move || {
                hub.shared_mcp_with_ops(
                    &p,
                    1,
                    1,
                    move |dir| {
                        {
                            let mut entered = lock(&build_entered.0);
                            *entered = true;
                            build_entered.1.notify_all();
                        }
                        {
                            let mut allow = lock(&allow_build.0);
                            while !*allow {
                                allow = allow_build.1.wait(allow).unwrap();
                            }
                        }
                        let manager = Arc::new(slim_core::mcp::McpManager::new(
                            BTreeMap::new(),
                            dir.to_path_buf(),
                            slim_core::process::ExecutableResolver::default(),
                        ));
                        let spec = slim_core::mcp::McpServerSpec::new(
                            "orphan",
                            slim_core::mcp::McpTransport::Stdio {
                                command: "orphan-test".into(),
                                args: Vec::new(),
                                env: BTreeMap::new(),
                            },
                        );
                        manager.insert_connection(
                            spec,
                            Arc::new(BlockingEndConn {
                                end_started: Arc::clone(&end_started),
                                allow_end: Arc::clone(&allow_end),
                                waker: Arc::clone(&end_waker),
                                end_finished: Arc::clone(&end_finished),
                            }),
                            Vec::new(),
                        );
                        Ok(Some(McpHandle::new(manager)))
                    },
                    |_, _| Ok(()),
                )
            })
        };

        {
            let mut entered = lock(&build_entered.0);
            while !*entered {
                entered = build_entered.1.wait(entered).unwrap();
            }
        }

        let shutdown_done = Arc::new((Mutex::new(false), Condvar::new()));
        let shutdown_thread = {
            let hub = Arc::clone(&hub);
            let shutdown_done = Arc::clone(&shutdown_done);
            std::thread::spawn(move || {
                hub.shutdown_all(Instant::now() + Duration::from_secs(2));
                let mut done = lock(&shutdown_done.0);
                *done = true;
                shutdown_done.1.notify_all();
            })
        };

        // Wait until `shutdown_all` has acquired both `mcp` and `lsp` shutdown flags
        // and is waiting on the inflight slot before letting `build_fn` return.
        while !lock(&hub.lsp).shutting_down {
            std::thread::yield_now();
        }
        {
            let mut allow = lock(&allow_build.0);
            *allow = true;
            allow_build.1.notify_all();
        }

        {
            let mut started = lock(&end_started.0);
            while !*started {
                started = end_started.1.wait(started).unwrap();
            }
        }

        // `shutdown_all` must remain blocked while orphan `end_session` is still running.
        {
            let done = lock(&shutdown_done.0);
            let (done, _) = shutdown_done
                .1
                .wait_timeout(done, Duration::from_millis(25))
                .unwrap();
            assert!(
                !*done,
                "shutdown_all returned before orphan MCP shutdown finished"
            );
        }

        allow_end.store(true, Ordering::Release);
        if let Some(w) = lock(&end_waker).take() {
            w.wake();
        }

        assert!(build_thread.join().unwrap().is_none());
        shutdown_thread.join().unwrap();
        assert!(end_finished.load(Ordering::Acquire));
    }
}
