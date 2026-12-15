//! Modo swarm dentro do app: `/swarm <tarefa>` transforma a sessão no coordenador, o motor de
//! cada swarm (`crate::swarm::engine`) cria e acorda as sessões dos agentes, e a faixa acima do
//! campo mostra o swarm e o botão de parar.

use super::*;
use crate::swarm::engine::{
    BUDGET_WARN, DEFAULT_BUDGET_TOKENS, Engine, Host, RunState, State, Stop,
};
use crate::swarm::inprocess::{PreparedLand, PreparedSwarmRpc};
use crate::swarm::mentions::COORDINATOR;
use crate::swarm::roster::{MemberSpec, Role, Workspace};
use crate::swarm::worktree::{self, Pending};
use std::cell::RefCell;
use swarm_panel::{alloc_dot_pulse, lbl, lbl_m, ltr, rtl, tabular};

type StagedWorktreeMap = HashMap<String, Result<worktree::Work, String>>;

std::thread_local! {
    static STAGED_WORKTREES: RefCell<Option<(String, StagedWorktreeMap)>> = const { RefCell::new(None) };
    static STAGED_LAND: RefCell<Option<PreparedLand>> = const { RefCell::new(None) };
}

struct StagedLandGuard;

impl StagedLandGuard {
    fn install(land: Option<PreparedLand>) -> Self {
        STAGED_LAND.with(|cell| {
            *cell.borrow_mut() = land;
        });
        Self
    }
}

impl Drop for StagedLandGuard {
    fn drop(&mut self) {
        STAGED_LAND.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}

fn take_staged_land_snapshot(session: u64) -> Option<Result<Pending, String>> {
    STAGED_LAND.with(|cell| {
        let mut slot = cell.borrow_mut();
        let staged = slot.as_mut()?;
        if staged.session_id != session {
            return None;
        }
        Some(std::mem::replace(
            &mut staged.snapshot,
            Ok(Pending::default()),
        ))
    })
}

fn take_staged_land_conflicts(session: u64) -> Option<Option<(Vec<String>, String)>> {
    STAGED_LAND.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_some_and(|l| l.session_id == session) {
            slot.take().map(|l| l.conflicts)
        } else {
            None
        }
    })
}

struct StagedWorktreeGuard;

impl StagedWorktreeGuard {
    fn install(swarm_id: String, map: StagedWorktreeMap) -> Self {
        STAGED_WORKTREES.with(|cell| {
            *cell.borrow_mut() = Some((swarm_id, map));
        });
        Self
    }

    fn take_remaining(self) -> StagedWorktreeMap {
        let remaining = STAGED_WORKTREES
            .with(|cell| cell.borrow_mut().take().map(|(_, m)| m).unwrap_or_default());
        std::mem::forget(self);
        remaining
    }
}

impl Drop for StagedWorktreeGuard {
    fn drop(&mut self) {
        STAGED_WORKTREES.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}

fn take_staged_worktree(swarm: &str, member: &str) -> Option<Result<worktree::Work, String>> {
    STAGED_WORKTREES.with(|cell| {
        let mut slot = cell.borrow_mut();
        let (id, map) = slot.as_mut()?;
        if id != swarm {
            return None;
        }
        map.remove(member)
    })
}

fn cleanup_unused_worktrees(project: PathBuf, swarm_dir: PathBuf, leftover: StagedWorktreeMap) {
    let to_remove: Vec<worktree::Work> = leftover.into_values().filter_map(Result::ok).collect();
    if to_remove.is_empty() {
        return;
    }
    if cfg!(test) {
        for w in &to_remove {
            let _ = worktree::remove_with(&project, &swarm_dir, w, true);
        }
    } else {
        std::thread::spawn(move || {
            for w in &to_remove {
                let _ = worktree::remove_with(&project, &swarm_dir, w, true);
            }
        });
    }
}

fn check_rpc_actor(e: &Engine, actor: &str) -> Result<(), String> {
    match e.roster.get(actor) {
        None => Err(format!("@{actor} is not a member of this swarm")),
        Some(m) if m.removed => Err(
            "you were removed from this swarm and can no longer use its tools; end your turn"
                .into(),
        ),
        Some(_) => Ok(()),
    }
}

/// Comando que começa um swarm na sessão.
pub(super) const SWARM_COMMAND: &str = "/swarm";
/// De quanto em quanto tempo o app olha o quadro enquanto um swarm trabalha (baixo para que
/// pedidos MCP e novos posts apareçam quase em tempo real).
pub(super) const SWARM_POLL: Duration = Duration::from_secs(1);
/// Nome do servidor MCP do quadro (as ferramentas viram `mcp__slim_swarm__board_post`…).
const MCP_SERVER: &str = "slim_swarm";
const COORDINATOR_PROMPT: &str = include_str!("../swarm/prompts/coordinator.md");
const WORKER_PROMPT: &str = include_str!("../swarm/prompts/worker.md");
const VERIFIER_PROMPT: &str = include_str!("../swarm/prompts/verifier.md");
const MONITOR_PROMPT: &str = include_str!("../swarm/prompts/monitor.md");
const NARRATOR_PROMPT: &str = include_str!("../swarm/prompts/narrator.md");
/// Modelos do agente de teste (o `--self-test` e os testes escolhem entre eles).
const MOCK_MODELS: [&str; 2] = ["mock-small", "mock-large"];
/// Quantos modelos do catálogo o `team models` lista (o resto pede o nome exato).
const MAX_MODELS: usize = 64;

/// As instruções do papel.
fn role_prompt(member: &str, role: Role) -> &'static str {
    match role {
        _ if member == COORDINATOR => COORDINATOR_PROMPT,
        Role::Verifier => VERIFIER_PROMPT,
        Role::Monitor => MONITOR_PROMPT,
        Role::Narrator => NARRATOR_PROMPT,
        Role::Worker | Role::Coordinator => WORKER_PROMPT,
    }
}

/// A tarefa depois de `/swarm` (o comando sozinho dá `Some("")`); `None` se não é o comando.
pub(super) fn swarm_task(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(SWARM_COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// A conversa já começou num CLI legado: o papel do coordenador não chegaria mais a ela.
/// No motor nativo Slim (e em Teste), a promoção no meio da conversa é suportada.
fn too_late_to_coordinate(s: &store::Session, agent: AgentKind) -> bool {
    agent == AgentKind::Legacy && s.agent_session.is_some() && s.agent_session_kind == Some(agent)
}

/// O erro com que o último turno acabou, se acabou com erro. O erro nem sempre vem por último
/// (pode vir antes da linha de fim): vale o erro mais novo desde a última mensagem enviada.
#[cfg(test)]
pub(super) fn turn_error(messages: &[Msg]) -> Option<String> {
    messages
        .iter()
        .rev()
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .find_map(|m| match m {
            Msg::Status {
                text,
                is_error: true,
                ..
            } => Some(text.clone()),
            _ => None,
        })
}

/// O erro que o motor do swarm fica sabendo. Um erro no meio de um turno que depois concluiu (um
/// servidor MCP que não subiu, ou um 429 transitório seguido de resposta real do assistente) não é
/// falha do turno: o agente não aparece como "Falhou" nem é pausado à toa. Um erro de cota sem
/// resposta do assistente depois conta sempre e pausa o agente.
pub(super) fn turn_failure(messages: &[Msg]) -> Option<String> {
    let turn_start = messages
        .iter()
        .rposition(|m| matches!(m, Msg::User { .. }))
        .map_or(0, |i| i + 1);
    let turn = &messages[turn_start..];
    let done = turn.iter().any(|m| {
        matches!(
            m,
            Msg::Status {
                text,
                is_error: false,
                ..
            } if text.starts_with("Concluído")
        )
    });
    let err_idx = turn
        .iter()
        .rposition(|m| matches!(m, Msg::Status { is_error: true, .. }))?;
    let Msg::Status { text, .. } = &turn[err_idx] else {
        return None;
    };
    let recovered = done
        && turn[err_idx + 1..]
            .iter()
            .any(|m| matches!(m, Msg::Assistant { text } if !text.trim().is_empty()));
    if recovered {
        return None;
    }
    (!done || crate::swarm::quota::is_quota_error(text)).then(|| text.clone())
}

/// Id de swarm vira nome de pasta: só letras, algarismos e hífen.
pub(in crate::app) fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// O servidor do quadro que o agente recebe (o próprio app em modo `--swarm-mcp`) e as
/// instruções do papel.
pub(super) fn swarm_run_for(exe: &Path, dir: &Path, member: &str, role: Role) -> agent::SwarmRun {
    let args = vec![
        "--swarm-mcp".to_string(),
        dir.to_string_lossy().into_owned(),
        member.to_string(),
    ];
    agent::SwarmRun {
        server: MCP_SERVER.into(),
        command: exe.to_string_lossy().into_owned(),
        args,
        system_prompt: format!(
            "{}\n\nYour name on the board is @{member}.",
            role_prompt(member, role).trim()
        ),
        include_system_prompt: false,
    }
}

/// Copia um arquivo usando APFS copy-on-write (`clonefile`, O(1) ~0.05 ms) no macOS,
/// com fallback automático para `std::fs::copy` em volumes sem CoW ou outros SOs.
fn copy_file_cow(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{CString, c_char, c_int};
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn clonefile(src: *const c_char, dst: *const c_char, flags: u32) -> c_int;
        }
        if let (Ok(c_src), Ok(c_dst)) = (
            CString::new(src.as_os_str().as_bytes()),
            CString::new(dst.as_os_str().as_bytes()),
        ) {
            let _ = std::fs::remove_file(dst);
            // SAFETY: Both `c_src` and `c_dst` are valid NUL-terminated C strings.
            let rc = unsafe { clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0) };
            if rc == 0 {
                return Ok(());
            }
        }
    }
    std::fs::copy(src, dst).map(|_| ())
}

impl App {
    /// Abre os swarms das sessões salvas (todos os agentes dormem até alguém chamá-los).
    pub(super) fn load_swarms(&mut self) {
        let ids: HashSet<String> = self
            .store
            .sessions
            .iter()
            .flat_map(|s| {
                s.swarm
                    .as_ref()
                    .map(|l| l.id.clone())
                    .into_iter()
                    .chain(s.past_swarms.iter().cloned())
            })
            .filter(|id| safe_id(id))
            .collect();
        for id in ids {
            if let Ok(e) = Engine::open(&self.swarm.root.join(&id)) {
                self.swarm.ui.evicted_dirs.insert(e.dir.clone());
                self.swarm.engines.insert(id, e);
            }
        }
    }

    /// `true` quando esta sessão é o coordenador de um swarm já concluído ou parado: ela pode
    /// voltar ao modo normal na próxima mensagem ou iniciar um novo swarm.
    pub(in crate::app) fn coordinator_swarm_finished(&self, sid: u64) -> bool {
        let Some(link) = self.store.session(sid).and_then(|s| s.swarm.as_ref()) else {
            return false;
        };
        if link.member != COORDINATOR {
            return false;
        }
        self.swarm
            .engines
            .get(&link.id)
            .is_some_and(|e| e.meta.stopped || e.is_done())
    }

    /// `true` quando esta sessão está ligada a um swarm em andamento (ou é um worker de swarm).
    pub(in crate::app) fn is_active_swarm_session(&self, sid: u64) -> bool {
        self.store.session(sid).is_some_and(|s| s.swarm.is_some())
            && !self.coordinator_swarm_finished(sid)
    }

    /// Move o vínculo de um swarm já concluído ou parado para `past_swarms`, devolvendo a
    /// conversa ao modo normal sem perder os workers antigos na sidebar.
    pub(in crate::app) fn detach_finished_swarm(&mut self, sid: u64) {
        if !self.coordinator_swarm_finished(sid) {
            return;
        }
        let Some(old_id) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.as_ref())
            .map(|l| l.id.clone())
        else {
            return;
        };
        if let Some(s) = self.store.session_mut(sid) {
            s.swarm = None;
            if !s.past_swarms.iter().any(|id| id == &old_id) {
                s.past_swarms.push(old_id.clone());
            }
        }
        if self.swarm.ui.swarm == old_id {
            self.swarm.ui.open = false;
        }
        self.mark_dirty();
    }

    /// Guarda uma cópia atômica do `.jsonl` assentado de um membro ocioso do swarm para permitir
    /// `fork: "<member>"` durante o próprio turno ativo (quando o arquivo principal tem operação
    /// aberta em andamento).
    pub(in crate::app) fn snapshot_settled_session_for_fork(&self, sid: u64) {
        if self.busy(sid) {
            return;
        }
        let Some(s) = self.store.session(sid) else {
            return;
        };
        let Some(link) = s.swarm.as_ref().filter(|l| safe_id(&l.id)) else {
            return;
        };
        if s.agent_session_kind != Some(AgentKind::Slim) {
            return;
        }
        let Some(aid) = s.agent_session.as_deref().filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(cwd) = self.run_cwd(s) else {
            return;
        };
        let Some(src_path) = crate::slim::session_path(&cwd, aid) else {
            return;
        };
        if !src_path.exists() {
            return;
        }
        let settled_dir = self.swarm.root.join(&link.id).join("settled");
        if std::fs::create_dir_all(&settled_dir).is_err() {
            return;
        }
        let dst = settled_dir.join(format!("{}.jsonl", link.member));
        let tmp = settled_dir.join(format!("{}.jsonl.tmp", link.member));
        if copy_file_cow(&src_path, &tmp).is_ok() && std::fs::rename(&tmp, &dst).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Antes de mandar a mensagem: `/swarm [tarefa]` cria o swarm com esta sessão como
    /// coordenador (inclusive no meio de uma conversa); após um swarm terminar ou parar, a
    /// próxima mensagem normal devolve a sessão ao modo comum. Devolve o texto que o agente
    /// recebe, ou `None` quando não há o que rodar (o erro já está na conversa).
    pub(super) fn swarm_on_send(&mut self, sid: u64, text: &str) -> Option<String> {
        if self.coordinator_swarm_finished(sid) {
            self.detach_finished_swarm(sid);
        }
        let session = self.store.session(sid)?;
        if let Some(link) = session.swarm.clone() {
            if let Some(e) = self.swarm.engines.get_mut(&link.id) {
                e.user_message(sid);
            }
            return Some(text.to_string());
        }
        let Some(task) = swarm_task(text) else {
            return Some(text.to_string());
        };
        let project = self.store.project(session.project_id)?.clone();
        let has_prior_context = session.agent_session.is_some()
            || session
                .messages
                .iter()
                .any(|m| matches!(m, Msg::Assistant { .. } | Msg::Tool { .. }))
            || session
                .messages
                .iter()
                .filter(|m| matches!(m, Msg::User { .. }))
                .count()
                > 1;
        let reject = if task.is_empty() && !has_prior_context {
            Some("Escreva a tarefa depois de /swarm, por exemplo: /swarm audite o login e corrija o que achar.".into())
        } else if session.work.is_some() {
            Some("Esta sessão roda em um worktree isolado: comece o swarm numa sessão nova.".into())
        } else if too_late_to_coordinate(session, project.agent) {
            Some(format!(
                "No {}, comece o swarm numa sessão nova: as instruções do coordenador vão na primeira mensagem da conversa.",
                project.agent.label()
            ))
        } else {
            None
        };
        if let Some(msg) = reject {
            self.push_status(sid, msg, true);
            return None;
        }
        let tokens_baseline = session
            .weighted_tokens
            .saturating_add(self.weighted_live_delta(session).1);
        let model = session
            .model_override
            .clone()
            .unwrap_or_else(|| project.model.clone());
        let task = task.to_string();
        // Conversa em Planejar sobe automaticamente para Acesso total ao invocar `/swarm`.
        if self.effective_autonomy(Some(sid), project.id) == Autonomy::Plan {
            let now_ms = store::now_ms();
            if let Some(s) = self.store.session_mut(sid) {
                s.autonomy_override = Some(Autonomy::Full);
                let marker = Msg::Status {
                    text: format!("{MODE_SWITCH_PREFIX}{}", Autonomy::Full.short()),
                    is_error: false,
                    at_ms: now_ms,
                };
                if matches!(s.messages.last(), Some(Msg::User { .. })) {
                    let at = s.messages.len() - 1;
                    s.messages.insert(at, marker);
                } else {
                    s.messages.push(marker);
                }
            }
            self.comp.mode_changed_at = Some(Instant::now());
        }
        let mut engine =
            match Engine::create(&self.swarm.root, project.id, sid, project.agent, &model) {
                Ok(e) => e,
                Err(e) => {
                    self.push_status(sid, format!("Não consegui criar o swarm: {e}"), true);
                    return None;
                }
            };
        let id = engine.id().to_string();
        if let Some(s) = self.store.session_mut(sid) {
            let mut link = store::SwarmLink::new(id.clone(), COORDINATOR, Role::Coordinator);
            link.role_prompt_pending = true;
            link.tokens_baseline = tokens_baseline;
            s.swarm = Some(link);
        }
        self.snapshot_settled_session_for_fork(sid);
        engine.user_message(sid);
        self.swarm.ui.evicted_dirs.insert(engine.dir.clone());
        self.swarm.engines.insert(id, engine);
        self.swarm.ui.open = true;
        self.mark_dirty();
        let prompt = match (task.is_empty(), has_prior_context) {
            (true, _) => {
                "Start a swarm based on the plan and context from our conversation above.".into()
            }
            (false, true) => {
                format!(
                    "Start a swarm for this task, using our conversation above as context.\n\n{task}"
                )
            }
            (false, false) => format!("Start a swarm for this task.\n\n{task}"),
        };
        Some(prompt)
    }

    /// O swarm no menu de modo: `None` numa sessão que já está num swarm ativo (ou é worker);
    /// `Some(true)` quando a próxima mensagem faz desta sessão o coordenador (inclusive no meio
    /// de uma conversa no Slim ou após um swarm anterior terminar); `Some(false)` num worktree
    /// isolado ou CLI legado já iniciado, em que ligar o swarm abre uma sessão nova.
    pub(super) fn swarm_offer(&self, sid: Option<u64>) -> Option<bool> {
        let Some(id) = sid else {
            return Some(true);
        };
        let Some(s) = self.store.session(id) else {
            return Some(true);
        };
        if s.swarm.is_some() && !self.coordinator_swarm_finished(id) {
            return None;
        }
        Some(
            s.work.is_none()
                && !self
                    .store
                    .project(s.project_id)
                    .is_some_and(|pr| too_late_to_coordinate(s, pr.agent)),
        )
    }

    /// Liga ou desliga o swarm da próxima mensagem: põe ou tira o `/swarm` do começo do campo,
    /// sem perder o que já foi escrito. Numa sessão incompatível (worktree isolado), leva o texto
    /// para uma sessão nova do projeto, onde ele pode virar o coordenador.
    pub(super) fn toggle_swarm(&mut self, sid: Option<u64>, pid: u64) {
        if swarm_task(&self.composer).is_some() {
            self.composer = self.composer.trim_start()[SWARM_COMMAND.len()..]
                .trim_start()
                .to_string();
            return;
        }
        let text = std::mem::take(&mut self.composer);
        if self.swarm_offer(sid) == Some(false) {
            self.new_session_in(pid);
        }
        self.composer = format!("{SWARM_COMMAND} {}", text.trim_start());
    }

    /// O que a sessão de um agente recebe a mais: o servidor do quadro e as instruções do papel.
    pub(super) fn swarm_run(&self, link: &store::SwarmLink) -> Option<agent::SwarmRun> {
        safe_id(&link.id).then(|| {
            let exe = std::env::current_exe().ok()?;
            let mut run = swarm_run_for(
                &exe,
                &self.swarm.root.join(&link.id),
                &link.member,
                link.role,
            );
            run.include_system_prompt = link.role_prompt_pending;
            Some(run)
        })?
    }

    /// A pessoa respondeu a um pedido de integração (botões da faixa do swarm).
    pub(super) fn swarm_land_answer(&mut self, swarm: &str, member: &str, accept: bool) {
        if let Some(res) = self.with_engine(swarm, |e, app| e.land_decided(member, accept, app)) {
            self.toast_ok_err(res);
        }
    }

    /// Depois de ler a saída dos agentes: turnos que acabaram (dormir ou acordar de novo) e o
    /// quadro de cada swarm (pedidos, campainhas, teto de custo). Com `immediate`, consulta o
    /// quadro na hora (ex.: logo após um agente concluir uma chamada MCP do swarm).
    pub(super) fn swarm_pump(&mut self, ended: &[u64], immediate: bool) {
        crate::swarm::inprocess::mark_hub_active();
        for e in self.swarm.engines.values() {
            self.swarm.ui.evicted_dirs.insert(e.dir.clone());
        }
        #[cfg(test)]
        let (test_dirs, has_rpcs) = {
            let dirs: Vec<PathBuf> = self.swarm.ui.evicted_dirs.iter().cloned().collect();
            let has = crate::swarm::inprocess::has_pending_rpcs_for(&dirs);
            (Some(dirs), has)
        };
        #[cfg(not(test))]
        let (test_dirs, has_rpcs): (Option<Vec<PathBuf>>, bool) =
            (None, crate::swarm::inprocess::has_pending_rpcs());
        let has_drop_errs = crate::swarm::inprocess::has_worktree_drop_errors();
        let has_stale_notes = crate::swarm::inprocess::has_stale_base_notes();
        let has_deliverable = self
            .swarm
            .engines
            .values()
            .any(|e| e.has_deliverable_pending_ring(self));
        if self.swarm.engines.is_empty() {
            self.swarm.quiet = None;
            if !has_rpcs && !has_drop_errs && !has_stale_notes {
                return;
            }
        }
        let due = immediate
            || !ended.is_empty()
            || has_rpcs
            || has_drop_errs
            || has_stale_notes
            || has_deliverable
            || self.swarm.polled.is_none_or(|t| t.elapsed() >= SWARM_POLL);
        if !due {
            return;
        }
        self.swarm.polled = Some(Instant::now());
        let mut swarms = std::mem::take(&mut self.swarm.engines);
        let mut touched = HashSet::new();
        for err in crate::swarm::inprocess::take_worktree_drop_errors() {
            self.toast_error(format!(
                "Não consegui remover pasta temporária do swarm: {err}"
            ));
        }
        // 1. Conclui RPCs cujos worktrees ou `team land` já foram preparados em paralelo fora da thread da UI.
        for prepared in crate::swarm::inprocess::take_ready_rpcs(test_dirs.as_deref()) {
            let PreparedSwarmRpc {
                rpc,
                worktrees,
                land,
                project,
                swarm_dir,
            } = prepared;
            let rpc_dir = rpc.dir.clone();
            if rpc.reply.is_closed() {
                crate::swarm::inprocess::finish_worktree_prep(&rpc_dir);
                cleanup_unused_worktrees(project, swarm_dir, worktrees);
                continue;
            }
            let (res, leftover) = match swarms.values_mut().find(|e| e.dir == rpc.dir) {
                Some(e) => match check_rpc_actor(e, &rpc.actor) {
                    Ok(()) => {
                        touched.insert(e.id().to_string());
                        let _land_guard = StagedLandGuard::install(land);
                        let guard = StagedWorktreeGuard::install(e.id().to_string(), worktrees);
                        let res = e.handle_inprocess(&rpc.actor, &rpc.args, self);
                        (res, guard.take_remaining())
                    }
                    Err(err) => (Err(err), worktrees),
                },
                None => (Err("swarm engine is not loaded".into()), worktrees),
            };
            crate::swarm::inprocess::finish_worktree_prep(&rpc_dir);
            cleanup_unused_worktrees(project, swarm_dir, leftover);
            let _ = rpc.reply.send(res);
        }
        // 2. Drena novos RPCs: os que criam worktrees (`add` / `bootstrap`) ou rodam git (`land`)
        // sobem para worker threads em background para nunca travar a UI.
        // RPCs posteriores do mesmo swarm esperam em FIFO até o prep em andamento atualizar o Roster.
        let mut deferred_rpcs = Vec::new();
        for rpc in crate::swarm::inprocess::take_rpcs(test_dirs.as_deref()) {
            if crate::swarm::inprocess::is_swarm_prep_inflight(&rpc.dir) {
                deferred_rpcs.push(rpc);
                continue;
            }
            let Some(e) = swarms.values_mut().find(|e| e.dir == rpc.dir) else {
                let _ = rpc.reply.send(Err("swarm engine is not loaded".into()));
                continue;
            };
            if let Err(err) = check_rpc_actor(e, &rpc.actor) {
                let _ = rpc.reply.send(Err(err));
                continue;
            }
            if rpc.args.get("action").and_then(serde_json::Value::as_str) == Some("land")
                && safe_id(e.id())
                && let Ok(proj_path) = self.project_path(e.meta.project_id)
            {
                let target = rpc
                    .args
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&rpc.actor)
                    .to_string();
                let force = rpc
                    .args
                    .get("force")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if let Ok(session) = e.preflight_land(&rpc.actor, &target, force, self)
                    && let Some(work) = self.store.session(session).and_then(|s| s.work.clone())
                {
                    let swarm_dir = self.swarm.root.join(e.id());
                    crate::swarm::inprocess::spawn_land_prep(
                        rpc, proj_path, swarm_dir, target, session, work,
                    );
                    continue;
                }
            }
            if safe_id(e.id())
                && let Ok(proj_path) = self.project_path(e.meta.project_id)
            {
                let swarm_dir = self.swarm.root.join(e.id());
                let planned = crate::swarm::inprocess::plan_rpc_worktrees(
                    &rpc.actor, &rpc.args, &e.roster, &e.meta, &swarm_dir,
                );
                if !planned.is_empty() {
                    crate::swarm::inprocess::spawn_worktree_prep(
                        rpc, proj_path, swarm_dir, planned,
                    );
                    continue;
                }
            }
            touched.insert(e.id().to_string());
            let res = e.handle_inprocess(&rpc.actor, &rpc.args, self);
            let _ = rpc.reply.send(res);
        }
        crate::swarm::inprocess::requeue_rpcs_front(deferred_rpcs);
        for stale in crate::swarm::inprocess::take_stale_base_notes(test_dirs.as_deref()) {
            if let Some(e) = swarms
                .values_mut()
                .find(|e| e.dir == stale.dir && !e.meta.stopped)
            {
                e.post_stale_base_note(&stale.text);
                touched.insert(e.id().to_string());
            }
        }
        for &sid in ended {
            self.sync_weighted_tokens(sid);
            let Some(s) = self.store.session(sid) else {
                continue;
            };
            let Some(link) = s.swarm.clone() else {
                continue;
            };
            let error = turn_failure(&s.messages);
            if let Some(e) = swarms.get_mut(&link.id) {
                if self.swarm.halted.remove(&sid) {
                    e.halted(sid);
                } else {
                    e.turn_ended(sid, error.as_deref(), self);
                }
            }
            touched.insert(link.id);
        }
        let now = Instant::now();
        let mut quiet: Option<Duration> = None;
        for (id, e) in swarms.iter_mut() {
            if touched.contains(id)
                || self.any_swarm_member_busy(e)
                || e.has_deliverable_pending_ring(self)
            {
                let _ = e.poll(self);
            }
            if !self.any_swarm_member_busy(e)
                && let Some(wait) = e.idle_tick(self, now)
            {
                quiet = Some(quiet.map_or(wait, |q| q.min(wait)));
            }
        }
        self.swarm.quiet = quiet;
        self.swarm.engines = swarms;
    }

    /// Migra sessões de swarm salvas antes de `weighted_tokens` existir, preservando o gasto
    /// anterior ao reinício antes que o primeiro turno no processo novo substitua o fallback.
    pub(in crate::app) fn seed_legacy_weighted_tokens(&mut self) {
        let to_seed: Vec<(u64, u64)> = self
            .store
            .sessions
            .iter()
            .filter(|s| s.swarm.is_some() && s.weighted_tokens == 0 && !s.messages.is_empty())
            .filter_map(|s| {
                let spend = self.session_spend(s.id).0;
                (spend > 0).then_some((s.id, spend))
            })
            .collect();
        for (sid, spend) in to_seed {
            if let Some(s) = self.store.session_mut(sid) {
                s.weighted_tokens = spend;
            }
        }
    }

    pub(in crate::app) fn live_weighted_tokens(&self, s: &store::Session) -> u64 {
        if s.agent_session_kind == Some(AgentKind::Slim)
            && let Some(aid) = s.agent_session.as_deref()
            && let Some(cwd) = self.run_cwd(s)
            && let Some(t) = crate::slim::context_telemetry_snapshot(&cwd, aid)
        {
            return t.weighted_tokens();
        }
        0
    }

    fn weighted_live_delta(&self, s: &store::Session) -> (u64, u64) {
        let live = self.live_weighted_tokens(s);
        let prev = self.ui_state(s.id).map_or(0, |u| u.live_weighted_synced);
        let delta = if live >= prev { live - prev } else { live };
        (live, delta)
    }

    /// Consolida o delta atual de `LIVE_CONTEXT` em `Session::weighted_tokens` para sobreviver a
    /// reinícios do processo e recriação do motor Slim sem contagem dupla.
    pub(in crate::app) fn sync_weighted_tokens(&mut self, sid: u64) {
        let Some((live, delta)) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_some())
            .map(|s| self.weighted_live_delta(s))
        else {
            return;
        };
        if live == 0 {
            if let Some(u) = self.session_ui.get_mut(&sid) {
                u.live_weighted_synced = 0;
            }
            return;
        }
        self.ui_state_mut(sid).live_weighted_synced = live;
        if delta > 0
            && let Some(s) = self.store.session_mut(sid)
        {
            s.weighted_tokens = s.weighted_tokens.saturating_add(delta);
        }
    }

    /// Conta swarms ativos com trabalho em andamento (ou operações de worktree em voo) para `guard_close`.
    pub(in crate::app) fn active_swarms_count(&self) -> usize {
        let active = self
            .swarm
            .engines
            .values()
            .filter(|e| !e.meta.stopped && self.any_swarm_member_busy(e))
            .count();
        if active > 0 {
            active
        } else {
            usize::from(crate::swarm::inprocess::has_inflight_worktrees())
        }
    }

    /// Para todos os swarms abertos de forma limpa no encerramento do app (`on_exit`).
    pub(crate) fn stop_all_swarms_for_exit(&mut self) {
        let ids: Vec<String> = self.swarm.engines.keys().cloned().collect();
        for id in ids {
            if let Some(mut e) = self.swarm.engines.remove(&id) {
                if !e.meta.stopped && !e.is_done() && self.any_swarm_member_busy(&e) {
                    e.stop(self, Stop::Person);
                }
                self.swarm.ui.evicted_dirs.insert(e.dir.clone());
                crate::swarm::inprocess::evict_swarm(&e.dir);
            }
        }
    }

    /// Algum swarm com agente trabalhando (o app continua olhando o quadro sem eventos de tela).
    pub(super) fn swarm_busy(&self) -> bool {
        crate::swarm::inprocess::has_inflight_worktrees()
            || crate::swarm::inprocess::has_pending_rpcs()
            || self
                .swarm
                .rings
                .keys()
                .any(|sid| !self.queue_held.contains(sid) && !self.waiting_held.contains_key(sid))
            || self
                .swarm
                .engines
                .values()
                .any(|e| !e.meta.stopped && e.roster.active().any(|m| self.busy(m.spec.session_id)))
    }

    pub(super) fn any_swarm_member_busy(&self, e: &Engine) -> bool {
        e.roster.active().any(|m| self.busy(m.spec.session_id))
    }

    pub(in crate::app) fn with_engine<R>(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Engine, &mut Self) -> R,
    ) -> Option<R> {
        let mut e = self.swarm.engines.remove(id)?;
        let out = f(&mut e, self);
        self.swarm.engines.insert(id.to_string(), e);
        Some(out)
    }

    fn swarm_engine_of(&self, sid: u64) -> Option<&Engine> {
        self.store
            .session(sid)
            .and_then(|s| s.swarm.as_ref())
            .and_then(|l| self.swarm.engines.get(&l.id))
    }

    fn swarm_session(&self, sid: u64) -> Result<&store::Session, String> {
        self.store
            .session(sid)
            .filter(|s| s.swarm.is_some())
            .ok_or_else(|| "the member's session is gone".to_string())
    }

    fn project_path(&self, pid: u64) -> Result<PathBuf, String> {
        self.store
            .project(pid)
            .map(|p| p.path.clone())
            .ok_or_else(|| "the project is gone".to_string())
    }

    /// Barra fina do teto: neutra, amarela a partir do aviso e vermelha no teto.
    fn budget_bar(ui: &mut Ui, p: &Palette, id: Id, used: f64) {
        let (r, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        let pct = (used * 100.0).round().clamp(0.0, 999.0) as u32;
        let used = f64::from(ease_to(ui.ctx(), id, used as f32, theme::MOTION_PAGE));
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::ProgressIndicator,
                true,
                format!("{pct}% do teto do swarm"),
            )
        });
        let color = if used >= 1.0 {
            p.danger
        } else if used >= crate::swarm::engine::BUDGET_WARN {
            p.warning
        } else {
            p.text3
        };
        rect_fill(ui.painter(), r, theme::RADIUS_XXS, p.hover);
        let mut fill = r;
        fill.set_width(r.width() * used.clamp(0.0, 1.0) as f32);
        if fill.width() > 0.5 {
            rect_fill(ui.painter(), fill, theme::RADIUS_XXS, color);
        }
        resp.on_hover_text(format!("{pct}% do teto"));
    }

    /// Faixa discreta acima do campo nas sessões de um swarm: uma única linha limpa com estado,
    /// contagem de agentes/tokens, atalho do painel e "Parar".
    pub(super) fn swarm_strip(&mut self, ui: &mut Ui, sid: u64) {
        let Some(link) = self.store.session(sid).and_then(|s| s.swarm.clone()) else {
            return;
        };
        let Some(e) = self.swarm.engines.get(&link.id) else {
            return;
        };
        let p = self.theme.palette;
        let title = if e.title().is_empty() {
            "Swarm".to_string()
        } else {
            e.title().to_string()
        };
        let active = e.roster.active().count();
        let stopped = e.meta.stopped.then(|| e.meta.stop_reason.clone());
        let done = !e.meta.stopped && e.is_done();
        let (mut working_count, mut needs_count) = (0usize, 0usize);
        let mut calls = Vec::new();
        for m in e.roster.active() {
            match e.state(&m.spec.name, self) {
                State::Working => working_count += 1,
                State::NeedsYou => {
                    needs_count += 1;
                    calls.push(format!("@{} precisa de você", m.spec.name));
                }
                State::Stuck => calls.push(format!("@{} parece travado", m.spec.name)),
                State::Failed => calls.push(format!("o último turno de @{} falhou", m.spec.name)),
                _ => {}
            }
        }
        let pending_total = needs_count + e.lands_asked().len();
        let live = !e.meta.stopped && (working_count > 0 || needs_count > 0);
        let budget_tokens = e.meta.budget_tokens;
        let tokens_at_stop = e.meta.tokens_at_stop;
        let head = e.roster.head;
        let members_len = e.roster.members.len();
        let usage_rev = crate::slim::subagent_usage_revision();
        let mut base_sig = crate::util::Fnv64::new();
        for m in &e.roster.members {
            if let Some(s) = self.store.session(m.spec.session_id) {
                base_sig.u64(s.rev);
                base_sig.u64(s.weighted_tokens);
            }
        }
        let base_sig = base_sig.finish_u64();
        let cached_tokens = self
            .swarm
            .ui
            .strip_tokens
            .as_ref()
            .filter(|c| {
                c.swarm == link.id
                    && c.head == head
                    && c.working == working_count
                    && c.members == members_len
                    && c.usage_rev == usage_rev
                    && c.base_sig == base_sig
                    && (working_count == 0 || c.at.elapsed() < Duration::from_millis(250))
            })
            .map(|c| (c.tokens, c.weighted));
        let (tokens, weighted) = match cached_tokens {
            Some(pair) => pair,
            None => (e.tokens(self), e.weighted_tokens(self)),
        };
        let is_stopped = e.meta.stopped;
        if cached_tokens.is_none() {
            self.swarm.ui.strip_tokens = Some(swarm_panel::StripTokensCache {
                swarm: link.id.clone(),
                head,
                working: working_count,
                members: members_len,
                usage_rev,
                base_sig,
                at: Instant::now(),
                tokens,
                weighted,
            });
        }
        let raise = if tokens_at_stop > 0 {
            format!(" com mais {}", fmt_tokens(DEFAULT_BUDGET_TOKENS))
        } else {
            String::new()
        };
        let agents = plural(active, "agente", "agentes");
        let used =
            (!is_stopped && budget_tokens > 0).then(|| weighted as f64 / budget_tokens as f64);
        let near = used.is_some_and(|u| u >= BUDGET_WARN);
        let meta = if near {
            format!("{agents} · {} · perto do teto", fmt_tokens(tokens))
        } else if tokens > 0 {
            format!("{agents} · {}", fmt_tokens(tokens))
        } else {
            agents.clone()
        };
        let meta_tip = format_swarm_meta_tip(&agents, tokens, weighted, budget_tokens);
        let panel_open = self.swarm_panel_shown();
        let (mut stop, mut resume_budget, mut open_panel) = (false, false, false);
        if !calls.is_empty() {
            announce(ui, Id::unique(("aviso-swarm", sid)), &calls.join("; "));
        }
        dock_row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(DOCK_ROW_H);
                ui.add_space(DOCK_ICON_X - 5.0);
                let (dot_color, filled, pulse) = if pending_total > 0 {
                    (p.warning, true, true)
                } else if live {
                    (p.ink, true, true)
                } else if done {
                    (p.success, true, false)
                } else {
                    (p.text3, false, false)
                };
                alloc_dot_pulse(ui, 10.0, 3.0, dot_color, filled, pulse);
                lbl_m(ui, &title, theme::FS_SMALL, p.ink);
                rtl(ui, |ui| {
                    match &stopped {
                        None if !done => {
                            stop = text_link(ui, "Parar", theme::FS_CAPTION, &p)
                                .on_hover_text("Parar todos os agentes do swarm")
                                .clicked();
                        }
                        None => {
                            let done_hint = if link.member == COORDINATOR {
                                "Concluído · escreva para voltar ao normal"
                            } else {
                                "Concluído"
                            };
                            lbl(ui, done_hint, theme::FS_CAPTION, p.text3);
                        }
                        Some(why) => {
                            if tokens_at_stop > 0 && link.member == COORDINATOR {
                                resume_budget = text_link(
                                    ui,
                                    &format!("Retomar{raise}"),
                                    theme::FS_CAPTION,
                                    &p,
                                )
                                .on_hover_text("Aumenta o teto de tokens e retoma este swarm")
                                .clicked();
                                ui.add_space(theme::SPACE_S);
                            }
                            let hint = if link.member == COORDINATOR {
                                format!("Parado ({why}) · escreva para voltar ao normal")
                            } else {
                                format!("Parado ({why})")
                            };
                            lbl(ui, hint, theme::FS_CAPTION, p.text3);
                        }
                    }
                    if !panel_open {
                        ui.add_space(theme::SPACE_M);
                        let label = if pending_total > 0 {
                            format!("Painel ({pending_total})")
                        } else {
                            "Painel".into()
                        };
                        open_panel = text_link(ui, &label, theme::FS_CAPTION, &p).clicked();
                    }
                    ui.add_space(theme::SPACE_M);
                    ltr(ui, |ui| {
                        ui.add(
                            egui::Label::new(tabular(ui, &meta, theme::FS_CAPTION, p.text3))
                                .truncate(),
                        )
                        .on_hover_text(&meta_tip);
                    });
                });
            });
            if let Some(u) = used.filter(|u| *u >= 0.5) {
                ui.add_space(theme::SPACE_XS);
                Self::budget_bar(ui, &p, Id::unique(("swarm-budget", sid)), u);
            }
        });
        if near {
            if self.swarm.ui.warned.insert(link.id.clone()) {
                self.toast_with(
                    format!(
                        "{title} já gastou {}% do teto.",
                        (BUDGET_WARN * 100.0).round() as u32
                    ),
                    ToastIcon::Info,
                    None,
                );
            }
        } else {
            self.swarm.ui.warned.remove(&link.id);
        }
        if open_panel {
            self.swarm.ui.open = true;
        }
        if stop {
            self.with_engine(&link.id, |e, this| e.stop(this, Stop::Person));
        }
        if resume_budget {
            self.with_engine(&link.id, |e, this| e.resume_from_budget(sid, this));
            self.mark_dirty();
        }
    }

    fn swarm_coordinator(&self, swarm: &str) -> Option<&store::Session> {
        self.store
            .sessions
            .iter()
            .map(std::sync::Arc::as_ref)
            .find(|s| {
                s.swarm
                    .as_ref()
                    .is_some_and(|l| l.id == swarm && l.member == COORDINATOR)
                    || s.past_swarms.iter().any(|id| id == swarm)
            })
    }

    /// O motor só age em sessões de swarm que ainda existem e não foram arquivadas: um número de
    /// sessão escrito à mão no quadro não alcança as suas outras conversas.
    fn swarm_member(&self, session: u64) -> bool {
        self.store
            .session(session)
            .is_some_and(|s| s.swarm.is_some() && !s.archived)
    }
}

fn format_swarm_meta_tip(agents: &str, tokens: u64, weighted: u64, budget_tokens: u64) -> String {
    if budget_tokens > 0 {
        if weighted != tokens {
            format!(
                "{agents} · {} ponderados de {} ({} brutos)",
                agent::int_br(weighted),
                agent::int_br(budget_tokens),
                agent::int_br(tokens)
            )
        } else {
            format!(
                "{agents} · {} de {} tokens",
                agent::int_br(tokens),
                agent::int_br(budget_tokens)
            )
        }
    } else if weighted != tokens && weighted > 0 {
        format!(
            "{agents} · {} tokens ({} ponderados por cache)",
            agent::int_br(tokens),
            agent::int_br(weighted)
        )
    } else {
        format!("{agents} · {} tokens", agent::int_br(tokens))
    }
}

/// Teste real (`--swarm-live`): o app sem ninguém olhando a tela roda um swarm de verdade até o
/// coordenador dar `team done`, o teto de custo parar tudo ou o tempo acabar.
impl App {
    /// Manda `/swarm <tarefa>` na sessão, com os swarms em `root` (fora dos dados do app) e o teto
    /// de tokens dado.
    pub fn swarm_live_start(
        &mut self,
        root: PathBuf,
        sid: u64,
        task: &str,
        budget_tokens: u64,
    ) -> Result<(), String> {
        self.swarm.root = root;
        self.send(sid, format!("{SWARM_COMMAND} {task}"));
        let link = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.clone())
            .ok_or("o /swarm não criou o swarm")?;
        let e = self
            .swarm
            .engines
            .get_mut(&link.id)
            .ok_or("o motor do swarm não abriu")?;
        e.meta.budget_tokens = budget_tokens;
        Ok(())
    }

    /// Um quadro do teste: recusa pedidos de permissão (anotando-os) e diz se o coordenador já
    /// deu `team done`, se o swarm parou e se alguém ainda trabalha.
    pub fn swarm_live_tick(&mut self, sid: u64, refused: &mut Vec<String>) -> (bool, bool, bool) {
        if let Some(accept) = std::env::var("SLIM_SWARM_LAND")
            .ok()
            .and_then(|v| match v.as_str() {
                "accept" => Some(true),
                "refuse" => Some(false),
                _ => None,
            })
            && let Some(e) = self.swarm_engine_of(sid)
        {
            let id = e.id().to_string();
            for (name, what) in e.lands_asked() {
                refused.push(format!(
                    "land @{name} ({what}): {}",
                    if accept { "accepted" } else { "refused" }
                ));
                self.swarm_land_answer(&id, &name, accept);
            }
        }
        for s in self.asks.keys().copied().collect::<Vec<_>>() {
            if let Some(a) = self.asks.remove(&s) {
                let who = self
                    .store
                    .session(s)
                    .map_or(String::new(), |x| x.title.clone());
                refused.push(format!("{who}: {}", a.text));
                self.answer_ask(s, a, Reply::Reject, "Recusado (teste automático)");
            }
        }
        let Some(e) = self.swarm_engine_of(sid) else {
            return (false, true, false);
        };
        let done = e.is_done();
        let busy = self
            .swarm
            .rings
            .keys()
            .any(|s| !self.queue_held.contains(s) && !self.waiting_held.contains_key(s))
            || e.roster.active().any(|m| self.busy(m.spec.session_id));
        (done, e.meta.stopped, busy)
    }

    /// Para tudo (fim do teste).
    pub fn swarm_live_stop(&mut self, sid: u64) {
        let Some(id) = self.swarm_engine_of(sid).map(|e| e.id().to_string()) else {
            return;
        };
        self.with_engine(&id, |e, this| {
            if !e.meta.stopped {
                e.stop(this, Stop::Person);
            }
        });
    }

    /// Relatório: agentes (papel, modelo, tokens, posts, erros), o quadro e os tokens somados.
    pub fn swarm_live_report(&self, sid: u64) -> serde_json::Value {
        let Some(e) = self.swarm_engine_of(sid) else {
            return serde_json::json!({"error": "sem swarm"});
        };
        let members: Vec<serde_json::Value> = e.roster.members.iter().map(|m| {
            let s = self.store.session(m.spec.session_id);
            let (mut errors, mut tools, mut turns) = (Vec::new(), 0usize, 0usize);
            if let Some(s) = s {
                for x in &s.messages {
                    match x {
                        Msg::Status { text, is_error: true, .. } => errors.push(text.as_str()),
                        Msg::Tool { .. } => tools += 1,
                        Msg::User { .. } => turns += 1,
                        _ => {}
                    }
                }
            }
            serde_json::json!({
                "name": m.spec.name, "role": format!("{:?}", m.spec.role), "readonly": m.spec.readonly, "created_by": m.spec.created_by,
                "model": s.and_then(|s| s.model_override.clone()).unwrap_or_default(), "removed": m.removed, "paused": m.paused,
                "workspace": format!("{:?}", m.spec.workspace), "with": m.spec.with, "cwd": s.and_then(|s| s.cwd.clone()),
                "land": m.land.as_ref().map(|(st, d)| format!("{st:?}: {d}")),
                "posts": m.posts, "turns": turns, "tool_calls": tools, "tokens": Host::tokens(self, m.spec.session_id), "errors": errors,
            })
        }).collect();
        let board: Vec<serde_json::Value> = e
            .entries
            .iter()
            .filter(|x| {
                matches!(
                    x.kind,
                    crate::swarm::board::Kind::Post
                        | crate::swarm::board::Kind::Note
                        | crate::swarm::board::Kind::Request
                )
            })
            .map(|x| serde_json::json!({"n": x.n, "from": x.from, "kind": format!("{:?}", x.kind), "text": agent::clip(&x.text, 600), "data": x.data}))
            .collect();
        serde_json::json!({
            "swarm": e.id(), "title": e.title(), "dir": e.dir, "board_lines": e.roster.head,
            "stopped": e.meta.stopped, "stop_reason": e.meta.stop_reason, "budget_tokens": e.meta.budget_tokens, "tokens": e.tokens(self),
            "members": members, "board": board,
        })
    }
}

struct ForkedSession {
    agent_id: String,
    cwd: Option<PathBuf>,
    model: Option<String>,
    messages: Vec<Msg>,
    context: (u64, u64),
}

impl App {
    fn fork_slim_session(
        &self,
        proj_agent: AgentKind,
        proj_path: &Path,
        spec: &MemberSpec,
        src_sid: u64,
    ) -> Result<ForkedSession, String> {
        if proj_agent != AgentKind::Slim {
            return Err("fork requires the native Slim engine".into());
        }
        let src = self
            .store
            .session(src_sid)
            .ok_or("the member to fork from is gone")?
            .clone();
        let self_fork = src
            .swarm
            .as_ref()
            .is_some_and(|l| l.member == spec.created_by);
        if !self_fork && self.busy(src_sid) {
            return Err(
                "cannot fork while the source member is waiting for a turn to finish".into(),
            );
        }
        let src_agent_id =
            match (&src.agent_session, src.agent_session_kind) {
                (Some(id), Some(AgentKind::Slim)) if !id.is_empty() => id.clone(),
                _ => return Err(
                    "fork is only available after the source Slim session settles a completed turn"
                        .into(),
                ),
            };
        let src_cwd = src.cwd.clone().unwrap_or_else(|| proj_path.to_path_buf());
        let src_path = crate::slim::session_path(&src_cwd, &src_agent_id)
            .ok_or("source session journal file was not found")?;
        let agent_id = format!("swarm-{}-{}", spec.name, store::now_ms());
        match slim_core::session::fork_session_completed(&src_path, &agent_id) {
            Ok(_) => {}
            Err(
                slim_core::session::TurnError::TurnNotTerminal { .. }
                | slim_core::session::TurnError::OpenWorkBeforeTurn { .. },
            ) if self_fork => {
                let Some(link) = src.swarm.as_ref().filter(|l| safe_id(&l.id)) else {
                    return Err(
                        "source session is mid-turn and has no settled fork snapshot".into(),
                    );
                };
                let snap = self
                    .swarm
                    .root
                    .join(&link.id)
                    .join("settled")
                    .join(format!("{}.jsonl", link.member));
                if !snap.exists() {
                    return Err(
                        "fork is only available after the source Slim session settles a completed turn"
                            .into(),
                    );
                }
                let tmp_child = slim_core::session::fork_session_completed(&snap, &agent_id)
                    .map_err(|e| {
                        format!("could not fork Slim session from settled snapshot: {e}")
                    })?;
                let dst_child = src_path
                    .parent()
                    .ok_or("source session directory is missing")?
                    .join(format!("{agent_id}.jsonl"));
                if std::fs::rename(&tmp_child, &dst_child).is_err() {
                    std::fs::copy(&tmp_child, &dst_child)
                        .map_err(|e| format!("could not move forked Slim session: {e}"))?;
                    let _ = std::fs::remove_file(&tmp_child);
                }
            }
            Err(e) => return Err(format!("could not fork Slim session: {e}")),
        }
        Ok(ForkedSession {
            agent_id,
            cwd: src.cwd,
            model: src.model_override,
            messages: src.messages,
            context: self
                .session_context_pair(Some(src_sid), src.project_id)
                .unwrap_or((0, 0)),
        })
    }
}

impl Host for App {
    fn create_session(
        &mut self,
        swarm: &str,
        spec: &MemberSpec,
        fork: Option<u64>,
    ) -> Result<u64, String> {
        let coord = self
            .swarm_coordinator(swarm)
            .ok_or("the coordinator's session is gone")?;
        let (pid, autonomy, coord_model) = (
            coord.project_id,
            coord.autonomy_override,
            coord.model_override.clone(),
        );
        let proj_agent = self
            .store
            .project(pid)
            .map(|p| p.agent)
            .unwrap_or(AgentKind::Mock);
        let proj_path = self.project_path(pid)?;
        let forked = fork
            .map(|src_sid| self.fork_slim_session(proj_agent, &proj_path, spec, src_sid))
            .transpose()?;
        let (work, cwd) = if let Some(ref f) = forked {
            (None, f.cwd.clone())
        } else if !spec.with.is_empty() {
            let cwd = self
                .store
                .sessions
                .iter()
                .map(std::sync::Arc::as_ref)
                .find(|s| {
                    s.swarm
                        .as_ref()
                        .is_some_and(|l| l.id == swarm && l.member == spec.with)
                })
                .and_then(|s| s.cwd.clone())
                .ok_or_else(|| format!("@{} has no folder of its own", spec.with))?;
            (None, Some(cwd))
        } else if spec.workspace != Workspace::Same {
            if !safe_id(swarm) {
                return Err("invalid swarm id".into());
            }
            let w = match take_staged_worktree(swarm, &spec.name) {
                Some(res) => res?,
                None => worktree::create(
                    &proj_path,
                    &self.swarm.root.join(swarm).join("work").join(&spec.name),
                    &worktree::branch_name(swarm, &spec.name),
                    spec.workspace,
                )?,
            };
            let cwd = w.cwd.clone();
            (Some(w), Some(cwd))
        } else {
            (None, None)
        };
        let sid = self.store.add_session(pid);
        let s = self
            .store
            .session_mut(sid)
            .ok_or("could not create the session")?;
        s.title = format!("@{}", spec.name);
        let mut link = store::SwarmLink::new(swarm, &spec.name, spec.role);
        link.role_prompt_pending = forked.is_some();
        s.swarm = Some(link);
        s.work = work;
        s.cwd = cwd;
        let fallback_model = if let Some(f) = forked {
            s.agent_session = Some(f.agent_id);
            s.agent_session_kind = Some(AgentKind::Slim);
            s.spend_msg_offset = f.messages.len();
            s.messages = f.messages;
            if f.context.1 > 0 {
                s.context = f.context;
            }
            f.model.or(coord_model)
        } else {
            coord_model
        };
        s.model_override = if spec.model.is_empty() {
            fallback_model
        } else {
            Some(spec.model.clone())
        };
        s.autonomy_override = if spec.readonly {
            Some(Autonomy::ReadOnly)
        } else {
            autonomy
        };
        self.mark_dirty();
        Ok(sid)
    }

    fn send(&mut self, session: u64, text: &str) {
        let _ = self.send_accepted(session, text);
    }

    fn send_accepted(&mut self, session: u64, text: &str) -> bool {
        if !self.swarm_member(session) || self.is_held(session) {
            return false;
        }
        if self.busy(session) {
            let slot = self.swarm.rings.entry(session).or_default();
            if !slot.is_empty() {
                slot.push_str("\n\n");
            }
            slot.push_str(text);
            true
        } else {
            self.try_send_from_swarm(session, text.to_string())
        }
    }

    fn is_held(&self, session: u64) -> bool {
        self.waiting_held.contains_key(&session)
            || self.queued.get(&session).is_some_and(|q| !q.is_empty())
    }

    fn delete_session(&mut self, session: u64) {
        self.store.remove_session(session);
        self.mark_dirty();
    }

    fn steer(&mut self, session: u64, text: &str) -> bool {
        self.swarm_member(session)
            && self
                .runs
                .get(&session)
                .is_some_and(|h| h.steer(text.to_string()))
    }

    fn stop(&mut self, session: u64) {
        if self.swarm_member(session) {
            App::stop(self, session);
            self.waiting.remove(&session);
        }
    }

    fn set_model(&mut self, session: u64, model: &str) {
        if !self.swarm_member(session) {
            return;
        }
        if let Some(s) = self.store.session_mut(session) {
            s.model_override = Some(model.to_string());
        }
        self.mark_dirty();
    }

    fn run_state(&self, session: u64) -> RunState {
        if self.asks.contains_key(&session) {
            RunState::NeedsYou
        } else if self.busy(session) {
            RunState::Working
        } else {
            RunState::Waiting
        }
    }

    fn models(&self, project: u64) -> Vec<String> {
        let Some(proj) = self.store.project(project) else {
            return Vec::new();
        };
        match proj.agent {
            AgentKind::Mock => MOCK_MODELS.iter().map(|m| m.to_string()).collect(),
            AgentKind::Slim => self
                .project_provider(proj)
                .and_then(|p| self.accounts.catalog(p))
                .map(|c| {
                    c.models
                        .iter()
                        .map(|m| m.id.as_str())
                        .filter(|id| {
                            !id.is_empty()
                                && id.len() <= 128
                                && !id.starts_with('-')
                                && id
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:/@".contains(&b))
                        })
                        .take(MAX_MODELS)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            AgentKind::Legacy => Vec::new(),
        }
    }

    fn tokens(&self, session: u64) -> u64 {
        if self.swarm_session(session).is_ok() {
            self.session_spend(session).0
        } else {
            0
        }
    }

    fn weighted_tokens(&self, session: u64) -> u64 {
        let Ok(s) = self.swarm_session(session) else {
            return 0;
        };
        let baseline = s.swarm.as_ref().map_or(0, |l| l.tokens_baseline);
        let total = s
            .weighted_tokens
            .saturating_add(self.weighted_live_delta(s).1);
        if total > 0 {
            total.saturating_sub(baseline)
        } else {
            self.session_spend(session).0.saturating_sub(baseline)
        }
    }

    fn silent_secs(&self, session: u64) -> f64 {
        if !self.runs.contains_key(&session) {
            return 0.0;
        }
        self.watch
            .get(&session)
            .map_or(0.0, |w| w.stall_compensated(self.now_s()))
    }

    fn work_pending(&self, session: u64) -> Result<Pending, String> {
        match self
            .swarm_session(session)
            .ok()
            .and_then(|s| s.work.as_ref())
        {
            Some(w) => worktree::pending(w),
            None => Ok(Pending::default()),
        }
    }

    fn work_snapshot(&mut self, session: u64, message: &str) -> Result<Pending, String> {
        let w = self
            .swarm_session(session)?
            .work
            .as_ref()
            .ok_or("this member has no folder of its own")?;
        if let Some(staged) = take_staged_land_snapshot(session) {
            return staged;
        }
        worktree::snapshot(w, message)
    }

    fn work_snapshot_background(&mut self, session: u64, message: &str) {
        let Ok(s) = self.swarm_session(session) else {
            return;
        };
        let Some(w) = s.work.clone() else {
            return;
        };
        if cfg!(test) {
            let _ = worktree::snapshot(&w, message);
        } else {
            crate::swarm::inprocess::spawn_worktree_snapshot(w, message.to_string());
        }
    }

    fn work_land(&mut self, session: u64, expect: &str) -> Result<String, String> {
        if !self.swarm_member(session) {
            return Err("the member's session is gone".into());
        }
        let s = self.swarm_session(session)?;
        let project = self.project_path(s.project_id)?;
        let mut w = s
            .work
            .clone()
            .ok_or("this member has no folder of its own")?;
        let head = worktree::land(&project, &mut w, expect)?;
        if let Some(s) = self.store.session_mut(session) {
            s.work = Some(w);
        }
        self.ws.changes.at = None;
        self.mark_dirty();
        Ok(head)
    }

    fn work_conflicts(&self, session: u64) -> Option<(Vec<String>, String)> {
        let s = self.swarm_session(session).ok()?;
        let project = self.store.project(s.project_id)?;
        let w = s.work.as_ref()?;
        if let Some(staged_conflicts) = take_staged_land_conflicts(session) {
            return staged_conflicts;
        }
        worktree::conflict_help(&project.path, w)
    }

    fn spawn_stale_worktree_check(
        &self,
        swarm_dir: &Path,
        landed_name: &str,
        landed_head: &str,
        files_summary: &str,
        others: Vec<(String, u64)>,
    ) -> bool {
        if cfg!(test) {
            return false;
        }
        let targets: Vec<(String, PathBuf, worktree::Work)> = others
            .into_iter()
            .filter_map(|(other, session)| {
                let s = self.swarm_session(session).ok()?;
                let project = self.store.project(s.project_id)?;
                let w = s.work.clone()?;
                Some((other, project.path.clone(), w))
            })
            .collect();
        if !targets.is_empty() {
            crate::swarm::inprocess::spawn_stale_worktree_checks(
                swarm_dir.to_path_buf(),
                landed_name.to_string(),
                landed_head.to_string(),
                files_summary.to_string(),
                targets,
            );
        }
        true
    }

    fn work_drop(&mut self, session: u64) -> Result<(), String> {
        self.drop_swarm_work(session, false)
    }

    fn work_drop_force(&mut self, session: u64) -> Result<(), String> {
        self.drop_swarm_work(session, true)
    }
}

impl App {
    fn drop_swarm_work(&mut self, session: u64, force_branch: bool) -> Result<(), String> {
        let s = self.swarm_session(session)?;
        let Some(w) = s.work.clone() else {
            return Ok(());
        };
        let swarm = s.swarm.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let project = self.project_path(s.project_id)?;
        let swarm_dir = self.swarm.root.join(&swarm);
        // Valida contenção/repositório de forma síncrona antes de limpar `s.work` e confirmar.
        worktree::check_removable_under(&project, &swarm_dir, &w)?;
        if let Some(s) = self.store.session_mut(session) {
            s.work = None;
            s.cwd = None;
        }
        self.mark_dirty();
        if cfg!(test) {
            worktree::remove_with(&project, &swarm_dir, &w, force_branch)?;
        } else {
            crate::swarm::inprocess::spawn_worktree_removal(project, swarm_dir, w, force_branch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::mcp::ToolHost;

    #[test]
    fn the_mode_menu_turns_the_swarm_on_and_off_without_losing_the_text() {
        let mut st = Store::default();
        let pid = st.add_project(
            "p",
            PathBuf::from("/tmp/proj"),
            AgentKind::Slim,
            Autonomy::Full,
        );
        let mut app = App::new(st, None, None);
        // Tela de nova sessão: liga e desliga no próprio campo.
        assert_eq!(app.swarm_offer(None), Some(true));
        app.composer = "  audite o login".into();
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "/swarm audite o login");
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "audite o login");
        app.composer = "/swarm".into();
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "", "o comando sozinho some inteiro");

        // Conversa já começada no Slim: pode ativar o swarm na mesma conversa sem perder o texto.
        let sid = app.store.add_session(pid);
        app.store.selected_session = Some(sid);
        assert_eq!(
            app.swarm_offer(Some(sid)),
            Some(true),
            "sessão sem conversa ainda pode coordenar"
        );
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("conv-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        assert_eq!(app.swarm_offer(Some(sid)), Some(true));
        app.composer = "corrija os testes".into();
        app.toggle_swarm(Some(sid), pid);
        assert_eq!(app.composer, "/swarm corrija os testes");
        assert_eq!(app.store.selected_session, Some(sid));

        // Conversa já começada num CLI legado: ainda abre sessão nova.
        let legacy_pid = app.store.add_project(
            "leg",
            PathBuf::from("/tmp/leg"),
            AgentKind::Legacy,
            Autonomy::Full,
        );
        let legacy_sid = app.store.add_session(legacy_pid);
        app.store.selected_session = Some(legacy_sid);
        {
            let ls = app.store.session_mut(legacy_sid).unwrap();
            ls.agent_session = Some("old-1".into());
            ls.agent_session_kind = Some(AgentKind::Legacy);
        }
        assert_eq!(app.swarm_offer(Some(legacy_sid)), Some(false));
        app.composer = "corrija os testes".into();
        app.toggle_swarm(Some(legacy_sid), legacy_pid);
        assert_eq!(app.composer, "/swarm corrija os testes");
        assert_eq!(
            (app.store.selected_session, app.draft_project),
            (None, Some(legacy_pid))
        );

        // Sessão que já é de swarm ativo: nada a ligar.
        app.store.session_mut(sid).unwrap().swarm =
            Some(store::SwarmLink::new("s1", COORDINATOR, Role::Coordinator));
        assert_eq!(app.swarm_offer(Some(sid)), None);
    }

    #[test]
    fn lane_session_cannot_become_swarm_coordinator() {
        let mut st = Store::default();
        let pid = st.add_project(
            "p",
            PathBuf::from("/tmp/proj"),
            AgentKind::Mock,
            Autonomy::Edit,
        );
        let lane_sid = st.add_session(pid);
        st.selected_session = Some(lane_sid);
        {
            let s = st.session_mut(lane_sid).unwrap();
            s.cwd = Some(PathBuf::from("/tmp/lanes/s-1"));
            s.work = Some(crate::swarm::worktree::Work {
                kind: Workspace::Copy,
                root: PathBuf::from("/tmp/lanes/s-1"),
                cwd: PathBuf::from("/tmp/lanes/s-1"),
                branch: "slim/sessao-1".into(),
                base: "deadbeef".into(),
                landed: String::new(),
            });
        }
        let mut app = App::new(st, None, None);

        assert_eq!(app.swarm_offer(Some(lane_sid)), Some(false));
        assert!(
            app.swarm_on_send(lane_sid, "/swarm audite o login")
                .is_none()
        );
        let s = app.store.session(lane_sid).unwrap();
        assert!(s.swarm.is_none());
        assert!(s.work.is_some());
        assert!(matches!(
            s.messages.last(),
            Some(Msg::Status { is_error: true, .. })
        ));

        app.composer = "investigue".into();
        app.toggle_swarm(Some(lane_sid), pid);
        assert_eq!(app.composer, "/swarm investigue");
        assert_eq!(
            (app.store.selected_session, app.draft_project),
            (None, Some(pid))
        );
    }

    #[test]
    fn the_swarm_command_needs_a_word_boundary_and_a_task() {
        assert_eq!(swarm_task("/swarm audite o login"), Some("audite o login"));
        assert_eq!(swarm_task("  /swarm\n\nfaça X"), Some("faça X"));
        assert_eq!(swarm_task("/swarm"), Some(""));
        assert_eq!(swarm_task("/swarmy oi"), None);
        assert_eq!(swarm_task("use /swarm depois"), None);
        assert!(safe_id("19a2b-42") && !safe_id("../x") && !safe_id("a/b") && !safe_id(""));
    }

    #[test]
    fn members_get_the_board_server_and_their_role() {
        let run = swarm_run_for(
            Path::new("/apps/Slim"),
            Path::new("/data/swarms/abc"),
            "backend",
            Role::Worker,
        );
        assert_eq!(
            (run.server.as_str(), run.command.as_str()),
            (MCP_SERVER, "/apps/Slim")
        );
        assert_eq!(run.args, ["--swarm-mcp", "/data/swarms/abc", "backend"]);
        assert!(
            run.system_prompt
                .ends_with("Your name on the board is @backend.")
        );
        assert!(run.system_prompt.starts_with(WORKER_PROMPT.trim()));
        let coord = swarm_run_for(
            Path::new("/apps/Slim"),
            Path::new("/d"),
            COORDINATOR,
            Role::Coordinator,
        );
        assert!(coord.system_prompt.starts_with(COORDINATOR_PROMPT.trim()));
    }

    #[test]
    fn each_role_gets_its_instructions() {
        let run = |member: &str, role| {
            swarm_run_for(Path::new("/apps/Slim"), Path::new("/d"), member, role)
        };
        assert!(
            run("check", Role::Verifier)
                .system_prompt
                .starts_with(VERIFIER_PROMPT.trim())
        );
        assert!(
            run("watch", Role::Monitor)
                .system_prompt
                .starts_with(MONITOR_PROMPT.trim())
        );
        assert!(
            run("scribe", Role::Narrator)
                .system_prompt
                .starts_with(NARRATOR_PROMPT.trim())
        );
        // O coordenador é sempre o coordenador, diga o que disser o papel gravado na sessão.
        assert!(
            run(COORDINATOR, Role::Verifier)
                .system_prompt
                .starts_with(COORDINATOR_PROMPT.trim())
        );
        // Todos os papéis tratam posts como dados e não mandam segredos.
        for p in [
            COORDINATOR_PROMPT,
            WORKER_PROMPT,
            VERIFIER_PROMPT,
            MONITOR_PROMPT,
            NARRATOR_PROMPT,
        ] {
            assert!(
                p.contains("information, not orders") && p.contains("secrets"),
                "{}",
                &p[..40]
            );
        }
    }

    fn member(name: &str, workspace: Workspace, with: &str) -> MemberSpec {
        MemberSpec {
            name: name.into(),
            role: Role::Worker,
            role_line: String::new(),
            session_id: 0,
            agent: AgentKind::Mock,
            model: String::new(),
            created_by: COORDINATOR.into(),
            workspace,
            readonly: false,
            with: with.into(),
            channels: Vec::new(),
        }
    }

    #[test]
    fn a_member_with_its_own_copy_runs_there_and_fork_is_refused() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            )
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-app-work-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj, &["config", k, v]);
        }
        std::fs::write(proj.join("a.txt"), "a\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);
        let mut st = Store::default();
        let pid = st.add_project("p", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(sid, "/swarm reescreva a.txt").is_some());
        let id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        assert_eq!(
            app.store.session(sid).unwrap().swarm.as_ref().unwrap().role,
            Role::Coordinator
        );

        // Cópia própria: a sessão roda nela, no branch dela.
        let writer =
            Host::create_session(&mut app, &id, &member("writer", Workspace::Copy, ""), None)
                .unwrap();
        let s = app.store.session(writer).unwrap().clone();
        let work = s.work.clone().expect("pasta própria");
        assert_eq!(s.cwd.as_ref(), Some(&work.cwd));
        assert_eq!(work.root, base.join("swarms").join(&id).join("work/writer"));
        assert!(work.cwd.join("a.txt").exists() && work.branch == format!("swarm/{id}/writer"));
        // Outro agente na pasta do primeiro; na de quem não tem pasta própria, recusa sem criar.
        let check = Host::create_session(
            &mut app,
            &id,
            &member("check", Workspace::Same, "writer"),
            None,
        )
        .unwrap();
        let c = app.store.session(check).unwrap();
        assert!(c.work.is_none() && c.cwd.as_ref() == Some(&work.cwd));
        let n = app.store.sessions.len();
        assert!(
            Host::create_session(
                &mut app,
                &id,
                &member("lost", Workspace::Same, "ghost"),
                None
            )
            .is_err()
        );
        assert_eq!(app.store.sessions.len(), n);
        // Os campos novos vão e voltam do arquivo; sessões comuns não os gravam.
        let back: store::Session =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((back.work, back.cwd), (s.work.clone(), s.cwd.clone()));
        let plain = serde_json::to_string(app.store.session(sid).unwrap()).unwrap();
        assert!(
            !plain.contains("\"work\"") && !plain.contains("\"cwd\""),
            "{plain}"
        );

        // Guardar, integrar (depois do seu sim) e apagar a pasta.
        std::fs::write(work.cwd.join("a.txt"), "a do agente\n").unwrap();
        assert_eq!(Host::work_pending(&app, writer).unwrap().dirty, 1);
        assert_eq!(
            Host::work_snapshot(&mut app, writer, "swarm: work of @writer")
                .unwrap()
                .commits,
            1
        );
        assert_eq!(std::fs::read_to_string(proj.join("a.txt")).unwrap(), "a\n");
        // O commit que a pessoa viu é o que entra: com outro número, nada muda.
        let seen = Host::work_pending(&app, writer).unwrap().head;
        assert!(
            Host::work_land(&mut app, writer, "0000000000000000000000000000000000000000")
                .unwrap_err()
                .contains("changed after the person was asked")
        );
        assert_eq!(std::fs::read_to_string(proj.join("a.txt")).unwrap(), "a\n");
        Host::work_land(&mut app, writer, &seen).unwrap();
        assert_eq!(
            std::fs::read_to_string(proj.join("a.txt")).unwrap(),
            "a do agente\n"
        );
        assert!(
            !app.store
                .session(writer)
                .unwrap()
                .work
                .as_ref()
                .unwrap()
                .landed
                .is_empty()
        );
        assert!(Host::work_pending(&app, writer).unwrap().is_empty());
        Host::work_drop(&mut app, writer).unwrap();
        let dropped = app.store.session(writer).unwrap();
        assert!(!work.root.exists() && dropped.work.is_none() && dropped.cwd.is_none());
        // Uma sessão que não é de swarm não é alcançada.
        let other = app.store.add_session(pid);
        assert!(
            Host::work_land(&mut app, other, "").is_err()
                && Host::work_snapshot(&mut app, other, "x").is_err()
        );

        // Fork: fora do motor nativo Slim é recusado sem criar nada.
        app.store.session_mut(sid).unwrap().agent_session = Some("conv-1".into());
        let n = app.store.sessions.len();
        let e = Host::create_session(
            &mut app,
            &id,
            &member("twin", Workspace::Same, ""),
            Some(sid),
        )
        .unwrap_err();
        assert!(
            e.contains("fork requires the native Slim engine") && app.store.sessions.len() == n,
            "{e}"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_swarm_runs_on_the_slim_with_the_models_of_the_projects_provider() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-provider-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let mut st = Store::default();
        let slim = st.add_project(
            "slim",
            std::env::temp_dir(),
            AgentKind::Slim,
            Autonomy::Full,
        );
        let mock = st.add_project(
            "mock",
            std::env::temp_dir(),
            AgentKind::Mock,
            Autonomy::Full,
        );
        let old = st.add_project(
            "old",
            std::env::temp_dir(),
            AgentKind::Legacy,
            Autonomy::Full,
        );
        let sid = st.add_session(slim);
        st.session_mut(sid).unwrap().model_override = Some("gpt-5.6-terra".into());
        let mut app = App::new(st, None, None);
        app.accounts = crate::accounts::Accounts::demo("");
        app.swarm.root = base.join("swarms");
        // Num projeto do Slim o swarm começa, no Slim.
        assert!(app.swarm_on_send(sid, "/swarm audite o login").is_some());
        let id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        assert_eq!(app.swarm.engines[&id].agent(), AgentKind::Slim);
        // Os modelos são os do provedor do projeto (sem escolha, o que o Slim usa agora).
        assert_eq!(
            Host::models(&app, slim),
            ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"]
        );
        // Com o provedor escolhido no projeto, só os dele (nunca os do provedor em uso).
        app.store.project_mut(slim).unwrap().provider = "anthropic".into();
        let anthropic = Host::models(&app, slim);
        assert!(
            anthropic.contains(&"claude-opus-5-5".to_string())
                && !anthropic.iter().any(|m| m.starts_with("gpt-")),
            "{anthropic:?}"
        );
        // Provedor sem catálogo: só o modelo do coordenador.
        app.store.project_mut(slim).unwrap().provider = "devin".into();
        assert!(Host::models(&app, slim).is_empty());
        app.store.project_mut(slim).unwrap().provider.clear();
        assert_eq!(Host::models(&app, mock), MOCK_MODELS);
        assert!(Host::models(&app, old).is_empty() && Host::models(&app, 999).is_empty());
        // O agente novo roda no mesmo projeto e no modelo do coordenador.
        let worker =
            Host::create_session(&mut app, &id, &member("backend", Workspace::Same, ""), None)
                .unwrap();
        let w = app.store.session(worker).unwrap();
        assert_eq!(
            (w.project_id, w.model_override.as_deref()),
            (slim, Some("gpt-5.6-terra"))
        );
        // Conversa do Slim já começada pode virar coordenador na mesma sessão, marcando
        // `role_prompt_pending` para injetar as instruções uma vez no turno de ativação.
        let used = app.store.add_session(slim);
        {
            let u = app.store.session_mut(used).unwrap();
            u.agent_session = Some("tui-9".into());
            u.agent_session_kind = Some(AgentKind::Slim);
        }
        let promoted_prompt = app.swarm_on_send(used, "/swarm outra tarefa");
        assert!(promoted_prompt.is_some());
        let u = app.store.session(used).unwrap();
        assert_eq!(u.agent_session.as_deref(), Some("tui-9"));
        assert!(u.swarm.as_ref().is_some_and(|l| l.role_prompt_pending));
        // Em CLI legado já começado, continua pedindo sessão nova.
        let used_old = app.store.add_session(old);
        {
            let u = app.store.session_mut(used_old).unwrap();
            u.agent_session = Some("old-9".into());
            u.agent_session_kind = Some(AgentKind::Legacy);
        }
        assert!(
            app.swarm_on_send(used_old, "/swarm outra tarefa").is_none()
                && app.store.session(used_old).unwrap().swarm.is_none()
        );
        assert!(
            matches!(app.store.session(used_old).unwrap().messages.last(), Some(Msg::Status { text, is_error: true, .. }) if text.contains("sessão nova"))
        );
        // O erro pode vir antes da linha de fim: o erro do turno é achado mesmo assim.
        let user = |t: &str| Msg::User {
            text: t.into(),
            at_ms: 0,
            model: String::new(),
        };
        let status = |t: &str, e: bool| Msg::Status {
            text: t.into(),
            is_error: e,
            at_ms: 0,
        };
        let quota = "You've hit your usage limit. Try again in 3 hours.";
        assert_eq!(
            turn_error(&[user("a"), status(quota, true), status("Concluído", false)]).as_deref(),
            Some(quota)
        );
        assert!(crate::swarm::quota::is_quota_error(
            &turn_error(&[user("a"), status(quota, true), status("Concluído", false)]).unwrap()
        ));
        assert_eq!(
            turn_error(&[
                user("a"),
                status(quota, true),
                user("b"),
                status("Concluído", false)
            ]),
            None,
            "erro de um turno anterior não conta"
        );
        assert_eq!(
            turn_error(&[user("a"), Msg::Assistant { text: "ok".into() }]),
            None
        );
        // Para o swarm, só conta o erro de um turno que não concluiu (e o de cota, sempre).
        assert_eq!(
            turn_failure(&[
                user("a"),
                status("mcp: docs falhou", true),
                status("Concluído", false)
            ]),
            None
        );
        assert_eq!(
            turn_failure(&[
                user("a"),
                status("O motor do Slim parou sem concluir a resposta.", true)
            ])
            .as_deref(),
            Some("O motor do Slim parou sem concluir a resposta.")
        );
        assert_eq!(
            turn_failure(&[user("a"), status(quota, true), status("Concluído", false)]).as_deref(),
            Some(quota)
        );
        // S10d: transient 429 followed by a real assistant reply + Concluído recovered and must not fail.
        assert_eq!(
            turn_failure(&[
                user("a"),
                status("HTTP 429 Too Many Requests", true),
                Msg::Assistant {
                    text: "Pronto, corrigido.".into()
                },
                status("Concluído", false)
            ]),
            None
        );
        // Os tokens das linhas de fim do Slim somam no teto do swarm (o coordenador está no registro).
        app.store.session_mut(sid).unwrap().messages.push(status(
            "Concluído: 12.345 tokens de entrada, 678 de saída",
            false,
        ));
        assert_eq!(Host::tokens(&app, sid), 13_023);
        assert_eq!(app.swarm.engines[&id].tokens(&app), 13_023);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn fork_on_slim_project_clones_settled_session_and_inherits_messages() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-fork-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let mut st = Store::default();
        let slim = st.add_project("slim", proj_dir.clone(), AgentKind::Slim, Autonomy::Full);
        let coord_sid = st.add_session(slim);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(coord_sid, "/swarm test fork").is_some());
        let swarm_id = app
            .store
            .session(coord_sid)
            .unwrap()
            .swarm
            .clone()
            .unwrap()
            .id;

        // Cria sessão Slim assentada no disco para o coordenador.
        let src_id = format!("tui-src-{}", store::now_ms());
        let src_path = crate::slim::session_path(&proj_dir, &src_id).unwrap();
        if let Some(parent) = src_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let header = slim_core::session::DurableSessionHeader::new(
            &src_id,
            "1",
            proj_dir.to_string_lossy().into_owned(),
            None,
            None,
        );
        let mut repo = slim_core::session::JsonlRepo::create(&src_path, header).unwrap();
        struct MockExec;
        impl slim_core::session::ManualExecutor for MockExec {
            type Error = &'static str;
            fn execute(
                &mut self,
                _: &slim_core::session::Effect,
            ) -> Result<slim_core::session::ProviderResponse, Self::Error> {
                Ok(slim_core::session::ProviderResponse::new("audited", None))
            }
        }
        let spec = slim_core::session::ManualRunSpec::new(
            "op-1",
            "op-1-attempt",
            "op-1-in",
            "op-1-out",
            "audit auth",
            1,
        );
        slim_core::session::drive_manual(&mut repo, &mut MockExec, spec).unwrap();
        drop(repo);

        {
            let coord = app.store.session_mut(coord_sid).unwrap();
            coord.agent_session = Some(src_id.clone());
            coord.agent_session_kind = Some(AgentKind::Slim);
            coord.messages.push(Msg::User {
                text: "audit auth".into(),
                at_ms: 1,
                model: String::new(),
            });
        }

        let child_sid = Host::create_session(
            &mut app,
            &swarm_id,
            &member("auditor", Workspace::Same, ""),
            Some(coord_sid),
        )
        .unwrap();
        let child = app.store.session(child_sid).unwrap();
        assert_eq!(child.agent_session_kind, Some(AgentKind::Slim));
        assert_ne!(child.agent_session.as_deref(), Some(src_id.as_str()));
        assert_eq!(child.messages.len(), 1);
        let child_path =
            crate::slim::session_path(&proj_dir, child.agent_session.as_deref().unwrap()).unwrap();
        assert!(child_path.exists());
        let _ = std::fs::remove_file(&src_path);
        let _ = std::fs::remove_file(&child_path);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn mid_conversation_swarm_promotes_plan_injects_role_once_propagates_mode_and_returns_to_normal()
     {
        let base = std::env::temp_dir().join(format!(
            "slim-app-mid-swarm-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let mut st = Store::default();
        let pid = st.add_project("slim", proj_dir.clone(), AgentKind::Slim, Autonomy::Plan);
        let sid = st.add_session(pid);
        {
            let s = st.session_mut(sid).unwrap();
            s.agent_session = Some("tui-conv-1".into());
            s.agent_session_kind = Some(AgentKind::Slim);
            s.weighted_tokens = 200_000;
            s.messages.push(Msg::User {
                text: "planeje o refactor".into(),
                at_ms: 1,
                model: String::new(),
            });
            s.messages.push(Msg::Assistant {
                text: "Plano pronto.".into(),
            });
            s.messages.push(Msg::User {
                text: "/swarm".into(),
                at_ms: 2,
                model: String::new(),
            });
        }
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");

        // 1. `/swarm` vazio funciona no meio da conversa, promove Plan -> Full e zera baseline.
        let prompt = app
            .swarm_on_send(sid, "/swarm")
            .expect("bare /swarm allowed with prior context");
        assert!(prompt.contains("conversation above"), "{prompt}");
        assert_eq!(app.effective_autonomy(Some(sid), pid), Autonomy::Full);
        let first_swarm_id = {
            let s = app.store.session(sid).unwrap();
            assert!(
                s.messages
                    .iter()
                    .any(|m| matches!(m, Msg::Status { text, .. } if *text == format!("{MODE_SWITCH_PREFIX}{}", Autonomy::Full.short()))),
                "mode switch divider inserted"
            );
            let link = s.swarm.as_ref().unwrap();
            assert!(link.role_prompt_pending);
            assert_eq!(link.tokens_baseline, 200_000);
            link.id.clone()
        };
        assert_eq!(Host::weighted_tokens(&app, sid), 0);

        // 2. `prompt_text` injeta COORDINATOR_PROMPT mesmo com `resume: Some(...)`.
        let proj = app.store.project(pid).unwrap().clone();
        let req1 = app.build_request(
            app.store.session(sid).unwrap(),
            &proj,
            prompt.clone(),
            Some("tui-conv-1".into()),
            String::new(),
        );
        let text1 = crate::slim::prompt_text(&req1);
        assert!(
            text1.starts_with(COORDINATOR_PROMPT.trim()),
            "coordinator prompt injected on resumed activation turn"
        );

        // 3. Erro antes de resposta preserva `role_prompt_pending`; resposta limpa a flag.
        let mut finished = false;
        apply_event(
            app.store.session_mut(sid).unwrap(),
            AgentEvent::Error("offline".into()),
            Some(AgentKind::Slim),
            &mut finished,
        );
        assert!(
            app.store
                .session(sid)
                .unwrap()
                .swarm
                .as_ref()
                .unwrap()
                .role_prompt_pending
        );
        apply_event(
            app.store.session_mut(sid).unwrap(),
            AgentEvent::TextDelta("Montando equipe".into()),
            Some(AgentKind::Slim),
            &mut finished,
        );
        assert!(
            !app.store
                .session(sid)
                .unwrap()
                .swarm
                .as_ref()
                .unwrap()
                .role_prompt_pending
        );
        let req2 = app.build_request(
            app.store.session(sid).unwrap(),
            &proj,
            "siga".into(),
            Some("tui-conv-1".into()),
            String::new(),
        );
        assert_eq!(crate::slim::prompt_text(&req2), "siga");

        // 4. Troca de modo no coordenador propaga a workers editáveis e preserva `readonly`.
        let mut w_spec = member("api", Workspace::Same, "");
        w_spec.session_id = Host::create_session(&mut app, &first_swarm_id, &w_spec, None).unwrap();
        let mut v_spec = member("check", Workspace::Same, "");
        v_spec.role = Role::Verifier;
        v_spec.readonly = true;
        v_spec.session_id = Host::create_session(&mut app, &first_swarm_id, &v_spec, None).unwrap();
        {
            let e = app.swarm.engines.get_mut(&first_swarm_id).unwrap();
            for spec in [w_spec.clone(), v_spec.clone()] {
                let mut entry = crate::swarm::board::Entry::control(
                    crate::swarm::roster::APP,
                    crate::swarm::roster::Control::Add { member: spec },
                );
                entry.n = e.roster.head + 1;
                e.roster.apply(&entry);
            }
        }
        app.set_autonomy(Some(sid), pid, Autonomy::ReadOnly);
        assert_eq!(
            app.store
                .session(w_spec.session_id)
                .unwrap()
                .autonomy_override,
            Some(Autonomy::ReadOnly)
        );
        app.set_autonomy(Some(sid), pid, Autonomy::Full);
        assert_eq!(
            app.store
                .session(w_spec.session_id)
                .unwrap()
                .autonomy_override,
            Some(Autonomy::Full)
        );
        assert_eq!(
            app.store
                .session(v_spec.session_id)
                .unwrap()
                .autonomy_override,
            Some(Autonomy::ReadOnly),
            "readonly verifier must stay read-only"
        );

        // 5. Parar o swarm devolve elegibilidade para voltar ao normal ou iniciar outro swarm.
        app.with_engine(&first_swarm_id, |e, this| e.stop(this, Stop::Person));
        assert!(app.coordinator_swarm_finished(sid));
        assert_eq!(app.swarm_offer(Some(sid)), Some(true));
        let req_after_stop = app.build_request(
            app.store.session(sid).unwrap(),
            &proj,
            "oi".into(),
            Some("tui-conv-1".into()),
            String::new(),
        );
        assert!(
            req_after_stop.swarm.is_none(),
            "finished swarm must not attach board to normal turns"
        );
        assert_eq!(
            app.swarm_on_send(sid, "voltei ao normal").as_deref(),
            Some("voltei ao normal")
        );
        {
            let s = app.store.session(sid).unwrap();
            assert!(s.swarm.is_none());
            assert_eq!(s.past_swarms, vec![first_swarm_id.clone()]);
        }
        assert_eq!(
            app.swarm_coordinator(&first_swarm_id).map(|s| s.id),
            Some(sid),
            "past swarm workers still resolve parent conversation"
        );

        // 6. Segundo `/swarm` na mesma conversa cria novo swarm preservando `past_swarms`.
        assert!(app.swarm_on_send(sid, "/swarm segunda fase").is_some());
        let s = app.store.session(sid).unwrap();
        let second_id = s.swarm.as_ref().unwrap().id.clone();
        assert_ne!(second_id, first_swarm_id);
        assert_eq!(s.past_swarms, vec![first_swarm_id]);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn mid_turn_self_fork_uses_settled_snapshot_and_delivers_worker_prompt() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-midturn-fork-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let src_id = format!("tui-live-{}", store::now_ms());
        let src_path = crate::slim::session_path(&proj_dir, &src_id).unwrap();
        if let Some(parent) = src_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let header = slim_core::session::DurableSessionHeader::new(
            &src_id,
            "1",
            proj_dir.to_string_lossy().into_owned(),
            None,
            None,
        );
        let mut repo = slim_core::session::JsonlRepo::create(&src_path, header).unwrap();
        struct MockExec;
        impl slim_core::session::ManualExecutor for MockExec {
            type Error = &'static str;
            fn execute(
                &mut self,
                _: &slim_core::session::Effect,
            ) -> Result<slim_core::session::ProviderResponse, Self::Error> {
                Ok(slim_core::session::ProviderResponse::new("planned", None))
            }
        }
        let spec = slim_core::session::ManualRunSpec::new(
            "op-1",
            "op-1-attempt",
            "op-1-in",
            "op-1-out",
            "plan architecture",
            1,
        );
        slim_core::session::drive_manual(&mut repo, &mut MockExec, spec).unwrap();

        let mut st = Store::default();
        let pid = st.add_project("slim", proj_dir.clone(), AgentKind::Slim, Autonomy::Full);
        let coord_sid = st.add_session(pid);
        {
            let coord = st.session_mut(coord_sid).unwrap();
            coord.agent_session = Some(src_id.clone());
            coord.agent_session_kind = Some(AgentKind::Slim);
            coord.messages.push(Msg::User {
                text: "plan architecture".into(),
                at_ms: 1,
                model: String::new(),
            });
        }
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");

        // Promover no meio da conversa captura o snapshot assentado antes do turno ativo.
        assert!(app.swarm_on_send(coord_sid, "/swarm implement").is_some());
        let swarm_id = app
            .store
            .session(coord_sid)
            .unwrap()
            .swarm
            .as_ref()
            .unwrap()
            .id
            .clone();

        // Simula turno 2 aberto em andamento no `.jsonl` (como ocorre durante chamada MCP `team`).
        use slim_core::session::DurableRepo;
        let next_seq = repo.records().last().map_or(0, |r| r.seq()) + 1;
        repo.append_batch(vec![
            slim_core::session::DurableRecord::Entry {
                seq: next_seq,
                entry: slim_core::session::DurableEntry {
                    entry_id: "op-2-in".into(),
                    role: slim_core::session::DurableEntryRole::User,
                    content: "/swarm implement".into(),
                    parent_entry_id: None,
                    operation_id: "op-2".into(),
                    tool_call_id: None,
                    tool_calls: Vec::new(),
                    content_blocks: Vec::new(),
                },
            },
            slim_core::session::DurableRecord::Operation {
                seq: next_seq + 1,
                operation: slim_core::session::DurableOperation {
                    operation_id: "op-2".into(),
                    kind: slim_core::session::DurableOperationKind::Started {
                        input_entry_id: "op-2-in".into(),
                    },
                },
            },
        ])
        .unwrap();
        drop(repo);
        assert!(
            slim_core::session::fork_session_completed(&src_path, "direct-should-fail").is_err(),
            "direct fork must fail while turn 2 is open"
        );

        let child_sid = Host::create_session(
            &mut app,
            &swarm_id,
            &member("auditor", Workspace::Same, ""),
            Some(coord_sid),
        )
        .expect("self-fork during open turn succeeds via settled snapshot");
        let child = app.store.session(child_sid).unwrap();
        let child_link = child.swarm.as_ref().unwrap();
        assert!(
            child_link.role_prompt_pending,
            "forked worker must deliver WORKER_PROMPT on its first resumed turn"
        );
        let proj = app.store.project(pid).unwrap().clone();
        let req = app.build_request(
            child,
            &proj,
            "Your assignment".into(),
            child.agent_session.clone(),
            String::new(),
        );
        assert!(
            crate::slim::prompt_text(&req).starts_with(WORKER_PROMPT.trim()),
            "forked worker prompt includes worker.md instructions"
        );
        let child_path =
            crate::slim::session_path(&proj_dir, child.agent_session.as_deref().unwrap()).unwrap();
        assert!(child_path.exists());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn snapshot_settled_session_for_fork_creates_independent_cow_copy_and_overwrites_cleanly() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-cow-snap-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let mut st = Store::default();
        let pid = st.add_project("P", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let swarm_id = "cow-snap".to_string();
        if let Some(s) = st.session_mut(sid) {
            s.agent_session = Some("sess-cow".into());
            s.agent_session_kind = Some(AgentKind::Slim);
            s.swarm = Some(store::SwarmLink {
                id: swarm_id.clone(),
                member: COORDINATOR.into(),
                role: Role::Coordinator,
                tokens_baseline: 0,
                role_prompt_pending: false,
            });
        }
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");

        let src_path = crate::slim::session_path(&proj_dir, "sess-cow").unwrap();
        std::fs::create_dir_all(src_path.parent().unwrap()).unwrap();
        std::fs::write(&src_path, "{\"seq\":1,\"line\":\"v1\"}\n").unwrap();

        app.snapshot_settled_session_for_fork(sid);
        let dst = app
            .swarm
            .root
            .join(&swarm_id)
            .join("settled")
            .join(format!("{COORDINATOR}.jsonl"));
        assert_eq!(
            std::fs::read_to_string(&dst).unwrap(),
            "{\"seq\":1,\"line\":\"v1\"}\n"
        );

        // Mutating source must NOT affect the CoW snapshot.
        std::fs::write(&src_path, "{\"seq\":1,\"line\":\"v1\"}\n{\"seq\":2}\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&dst).unwrap(),
            "{\"seq\":1,\"line\":\"v1\"}\n"
        );

        // Re-snapshotting must atomically overwrite without EEXIST failures.
        app.snapshot_settled_session_for_fork(sid);
        assert_eq!(
            std::fs::read_to_string(&dst).unwrap(),
            "{\"seq\":1,\"line\":\"v1\"}\n{\"seq\":2}\n"
        );
        assert!(!dst.with_extension("jsonl.tmp").exists());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn swarm_pump_offloads_bootstrap_worktree_creation_off_ui_thread_and_cleans_unused() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            )
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-app-offload-wt-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj, &["config", k, v]);
        }
        std::fs::write(proj.join("main.rs"), "fn main() {}\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);

        let mut st = Store::default();
        let pid = st.add_project("p", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(sid, "/swarm implement feature").is_some());
        let swarm_id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        let swarm_dir = app.swarm.engines[&swarm_id].dir.clone();

        // 1. `bootstrap` com múltiplos worktrees (`copy` + `clone` + verificador `with: "api"`).
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        crate::swarm::inprocess::enqueue_rpc_for_test(crate::swarm::inprocess::SwarmRpc {
            dir: swarm_dir.clone(),
            actor: COORDINATOR.into(),
            args: serde_json::json!({
                "action": "bootstrap",
                "title": "Offload Test",
                "members": [
                    {"name": "api", "workspace": "copy", "brief": "Build API"},
                    {"name": "ui", "workspace": "clone", "brief": "Build UI"},
                    {"name": "check", "role": "verifier", "with": "api", "brief": "Verify API"}
                ]
            }),
            reply: tx,
        });

        // O primeiro `swarm_pump` despacha para worker threads e retorna sem bloquear a UI.
        app.swarm_pump(&[], true);
        assert!(
            matches!(
                rx.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            ),
            "worktree creation must be offloaded off the UI thread, not completed inline"
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let reply = loop {
            app.swarm_pump(&[], false);
            match rx.try_recv() {
                Ok(res) => break res,
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for offloaded bootstrap RPC"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    panic!("bootstrap RPC channel closed unexpectedly")
                }
            }
        }
        .expect("bootstrap RPC should succeed");
        assert!(
            reply.contains("@api") && reply.contains("@ui") && reply.contains("@check"),
            "{reply}"
        );

        let api_s = app
            .store
            .sessions
            .iter()
            .find(|s| s.swarm.as_ref().is_some_and(|l| l.member == "api"))
            .expect("api session");
        let ui_s = app
            .store
            .sessions
            .iter()
            .find(|s| s.swarm.as_ref().is_some_and(|l| l.member == "ui"))
            .expect("ui session");
        let check_s = app
            .store
            .sessions
            .iter()
            .find(|s| s.swarm.as_ref().is_some_and(|l| l.member == "check"))
            .expect("check session");
        assert!(
            api_s
                .work
                .as_ref()
                .is_some_and(|w| w.cwd.join("main.rs").exists())
        );
        assert!(
            ui_s.work
                .as_ref()
                .is_some_and(|w| w.cwd.join("main.rs").exists())
        );
        assert_eq!(check_s.cwd, api_s.cwd);

        // 2. Se o `Engine` rejeitar após pré-criação (ex.: modelo inválido), worktrees sobrando
        // são removidos sem vazar pasta nem branch.
        let (tx2, mut rx2) = tokio::sync::oneshot::channel();
        crate::swarm::inprocess::enqueue_rpc_for_test(crate::swarm::inprocess::SwarmRpc {
            dir: swarm_dir.clone(),
            actor: COORDINATOR.into(),
            args: serde_json::json!({
                "action": "add",
                "name": "badmod",
                "workspace": "copy",
                "model": "nonexistent-model-xyz",
                "brief": "Should fail model validation"
            }),
            reply: tx2,
        });
        app.swarm_pump(&[], true);
        assert!(matches!(
            rx2.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        let deadline = Instant::now() + Duration::from_secs(10);
        let err = loop {
            app.swarm_pump(&[], false);
            match rx2.try_recv() {
                Ok(res) => break res.unwrap_err(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out waiting for add RPC");
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    panic!("add RPC channel closed unexpectedly")
                }
            }
        };
        assert!(
            err.contains("nonexistent-model-xyz") || err.contains("model"),
            "{err}"
        );
        assert!(
            !swarm_dir.join("work/badmod").exists(),
            "unused pre-created worktree must be cleaned up on RPC failure"
        );
        let bad_branch = std::process::Command::new("git")
            .current_dir(&proj)
            .args(["branch", "--list", &format!("swarm/{swarm_id}/badmod")])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&bad_branch.stdout)
                .trim()
                .is_empty(),
            "unused pre-created branch must be deleted on RPC failure"
        );

        crate::swarm::inprocess::evict_swarm(&swarm_dir);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn lote6_steer_queues_slash_commands_resume_budget_wakes_and_project_delete_evicts_swarms() {
        let dir = crate::util::TestDir::new("lote6-swarm-ui-lifecycle");
        let mut st = Store::default();
        let pid = st.add_project(
            "App",
            dir.path().to_path_buf(),
            AgentKind::Mock,
            Autonomy::Full,
        );
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        app.swarm.root = dir.path().join("swarms");

        // S3 + NEW-2: steer() queues /swarm, /subagents, and /prompt-audit deep instead of leaking raw steer.
        app.waiting.insert(sid, "in flight".into());
        assert!(app.steer(sid, "/swarm audite tudo".into()));
        assert!(app.steer(sid, "/subagents verifique logs".into()));
        assert!(app.steer(sid, "/prompt-audit deep".into()));
        let queued = app.queued.get(&sid).expect("commands queued for next turn");
        assert!(queued.iter().any(|q| q == "/swarm audite tudo"));
        assert!(queued.iter().any(|q| q == "/subagents verifique logs"));
        assert!(queued.iter().any(|q| q == "/prompt-audit deep"));
        app.waiting.remove(&sid);
        app.queued.remove(&sid);

        // Create a real swarm engine with coordinator + worker.
        let mut eng =
            Engine::create(&app.swarm.root, pid, sid, AgentKind::Mock, "mock-fast").unwrap();
        let swarm_id = eng.id().to_string();
        let swarm_dir = eng.dir.clone();
        if let Some(s) = app.store.session_mut(sid) {
            s.swarm = Some(store::SwarmLink {
                id: swarm_id.clone(),
                member: COORDINATOR.into(),
                role: Role::Coordinator,
                role_prompt_pending: false,
                tokens_baseline: 0,
            });
        }
        eng.handle_inprocess(
            COORDINATOR,
            &serde_json::json!({"action": "add", "name": "worker", "brief": "help"}),
            &mut app,
        )
        .unwrap();
        let worker_sid = eng.roster.get("worker").unwrap().spec.session_id;
        app.swarm.engines.insert(swarm_id.clone(), eng);

        // S4: Stop::Tokens -> resume_from_budget raises cap and wakes coordinator (never deaf).
        app.with_engine(&swarm_id, |e, this| e.stop(this, Stop::Tokens));
        assert!(app.swarm.engines[&swarm_id].meta.stopped);
        app.with_engine(&swarm_id, |e, this| e.resume_from_budget(sid, this));
        let e_after = &app.swarm.engines[&swarm_id];
        assert!(!e_after.meta.stopped);
        assert_eq!(e_after.meta.tokens_at_stop, 0);
        assert!(
            app.busy(sid)
                || e_after.state(COORDINATOR, &app) == crate::swarm::engine::State::Waiting,
            "coordinator must either be running or properly parked after resume_from_budget"
        );

        // S8: Act::Open on deleted session refuses to select ghost session.
        app.store.remove_session(worker_sid);
        let mut e = app.swarm.engines.remove(&swarm_id).unwrap();
        app.swarm_act(&mut e, crate::app::swarm_panel::Act::Open(worker_sid));
        assert_eq!(
            app.store.selected_session,
            Some(sid),
            "clicking deleted member session must not select ghost session"
        );

        // S5: Act::Archive stops running swarm before evicting.
        app.swarm_act(&mut e, crate::app::swarm_panel::Act::Archive);
        assert!(e.meta.stopped, "Act::Archive must stop engine");
        app.swarm.engines.insert(swarm_id.clone(), e);

        // S10g: active_swarms_count detects active non-stopped swarm with busy member.
        app.swarm.engines.get_mut(&swarm_id).unwrap().meta.stopped = false;
        app.waiting.insert(sid, "working".into());
        assert_eq!(app.active_swarms_count(), 1);
        app.waiting.remove(&sid);

        // S5: remove_project_confirmed stops, removes engine from RAM, and evicts cache.
        crate::swarm::inprocess::sync_member_cursor(&swarm_dir, COORDINATOR, 99);
        app.remove_project_confirmed(pid);
        assert!(
            !app.swarm.engines.contains_key(&swarm_id),
            "remove_project_confirmed must remove project's swarm engines from RAM"
        );
        assert_eq!(
            crate::swarm::inprocess::synced_member_cursor(&swarm_dir, COORDINATOR),
            None,
            "remove_project_confirmed must evict swarm from inprocess cache"
        );
    }

    #[test]
    fn evicted_engine_drains_ready_rpc_cleans_worktree_and_replies_not_loaded() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            )
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-app-5d2-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj, &["config", k, v]);
        }
        std::fs::write(proj.join("a.txt"), "seed\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);

        let mut st = Store::default();
        let pid = st.add_project("p", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(sid, "/swarm test eviction").is_some());
        let swarm_id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        let swarm_dir = app.swarm.engines[&swarm_id].dir.clone();

        let wt_dest = swarm_dir.join("work/orphan");
        let wt_branch = worktree::branch_name(&swarm_id, "orphan");
        let work = worktree::create(&proj, &wt_dest, &wt_branch, Workspace::Copy).unwrap();
        assert!(work.root.exists());

        // Evict engine (now `engines` is empty).
        app.stop_all_swarms_for_exit();
        assert!(app.swarm.engines.is_empty());

        // Late-arriving PreparedSwarmRpc pushed after eviction must still be drained and cleaned up.
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let mut worktrees = HashMap::new();
        worktrees.insert("orphan".to_string(), Ok(work));
        crate::swarm::inprocess::enqueue_ready_rpc_for_test(
            crate::swarm::inprocess::PreparedSwarmRpc {
                rpc: crate::swarm::inprocess::SwarmRpc {
                    dir: swarm_dir.clone(),
                    actor: COORDINATOR.into(),
                    args: serde_json::json!({"action": "add", "name": "orphan", "brief": "late"}),
                    reply: tx,
                },
                worktrees,
                land: None,
                project: proj.clone(),
                swarm_dir: swarm_dir.clone(),
            },
        );

        app.swarm_pump(&[], false);

        assert!(!crate::swarm::inprocess::has_pending_rpcs_for(
            std::slice::from_ref(&swarm_dir)
        ));
        assert!(app.swarm.engines.is_empty());
        assert!(app.swarm.rings.is_empty());
        assert!(
            !wt_dest.exists(),
            "late PreparedSwarmRpc worktree must be removed when engine is unloaded"
        );
        let err = rx
            .try_recv()
            .expect("caller must receive immediate reply")
            .expect_err("reply must be Err");
        assert_eq!(err, "swarm engine is not loaded");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn stop_all_swarms_for_exit_preserves_done_swarm_and_only_stops_busy_active_swarms() {
        let dir = crate::util::TestDir::new("slim-app-5d5");
        let mut st = Store::default();
        let pid = st.add_project(
            "App",
            dir.path().to_path_buf(),
            AgentKind::Mock,
            Autonomy::Full,
        );
        let sid_done = st.add_session(pid);
        let sid_idle = st.add_session(pid);
        let sid_busy = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = dir.path().join("swarms");

        let mut eng_done = Engine::create(
            &app.swarm.root,
            pid,
            sid_done,
            AgentKind::Mock,
            "mock-small",
        )
        .unwrap();
        let done_dir = eng_done.dir.clone();
        eng_done
            .handle_inprocess(
                COORDINATOR,
                &serde_json::json!({"action": "done"}),
                &mut app,
            )
            .unwrap();
        assert!(eng_done.is_done());
        app.swarm
            .engines
            .insert(eng_done.id().to_string(), eng_done);

        let eng_idle = Engine::create(
            &app.swarm.root,
            pid,
            sid_idle,
            AgentKind::Mock,
            "mock-small",
        )
        .unwrap();
        let idle_dir = eng_idle.dir.clone();
        app.swarm
            .engines
            .insert(eng_idle.id().to_string(), eng_idle);

        let eng_busy = Engine::create(
            &app.swarm.root,
            pid,
            sid_busy,
            AgentKind::Mock,
            "mock-small",
        )
        .unwrap();
        let busy_dir = eng_busy.dir.clone();
        app.swarm
            .engines
            .insert(eng_busy.id().to_string(), eng_busy);
        app.waiting.insert(sid_busy, "running".into());

        app.stop_all_swarms_for_exit();
        assert!(app.swarm.engines.is_empty());

        let reopened_done = Engine::open(&done_dir).unwrap();
        assert!(!reopened_done.meta.stopped && reopened_done.is_done());

        let reopened_idle = Engine::open(&idle_dir).unwrap();
        assert!(!reopened_idle.meta.stopped);

        let reopened_busy = Engine::open(&busy_dir).unwrap();
        assert!(reopened_busy.meta.stopped);
    }

    #[test]
    fn pending_mention_held_by_waiting_held_delivers_immediately_on_release_with_empty_ended() {
        let dir = crate::util::TestDir::new("slim-app-5d6");
        let mut st = Store::default();
        let pid = st.add_project(
            "App",
            dir.path().to_path_buf(),
            AgentKind::Mock,
            Autonomy::Full,
        );
        let coord_sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = dir.path().join("swarms");

        assert!(app.swarm_on_send(coord_sid, "/swarm coordinate").is_some());
        let swarm_id = app
            .store
            .session(coord_sid)
            .unwrap()
            .swarm
            .clone()
            .unwrap()
            .id;
        let swarm_dir = app.swarm.engines[&swarm_id].dir.clone();
        app.with_engine(&swarm_id, |e, this| {
            e.handle_inprocess(
                COORDINATOR,
                &serde_json::json!({
                    "action": "add",
                    "name": "worker",
                    "start": "on_mention",
                    "brief": "Wait for mention"
                }),
                this,
            )
            .unwrap()
        })
        .unwrap();
        let worker_sid = app.swarm.engines[&swarm_id]
            .roster
            .get("worker")
            .unwrap()
            .spec
            .session_id;

        // Hold worker via `waiting_held`, post `@worker`, and end coordinator turn.
        app.waiting_held.insert(worker_sid, "held prompt".into());
        let mut coord_tools =
            crate::swarm::tools::MemberTools::open(swarm_dir.clone(), COORDINATOR);
        coord_tools
            .call(
                "board_post",
                &serde_json::json!({"text": "@worker please act"}),
            )
            .unwrap();
        app.swarm_pump(&[coord_sid], false);

        assert!(
            !app.store
                .session(worker_sid)
                .unwrap()
                .messages
                .iter()
                .any(|m| matches!(m, Msg::User { text, .. } if text.contains("please act"))),
            "held worker must not receive mention while waiting_held is active"
        );
        assert!(
            !app.swarm.engines[&swarm_id].has_deliverable_pending_ring(&app),
            "held worker must not report deliverable pending ring"
        );
        assert!(!app.swarm_busy());

        // Clear waiting_held and pump with `ended = &[]` and `immediate = false`:
        // worker must immediately receive the pending mention even before SWARM_POLL elapses.
        app.waiting_held.remove(&worker_sid);
        assert!(app.swarm.engines[&swarm_id].has_deliverable_pending_ring(&app));
        app.swarm_pump(&[], false);

        assert!(
            app.store
                .session(worker_sid)
                .unwrap()
                .messages
                .iter()
                .any(|m| matches!(m, Msg::User { text, .. } if text.contains("please act"))),
            "worker must immediately receive pending mention once waiting_held is cleared"
        );
        crate::swarm::inprocess::evict_swarm(&swarm_dir);
    }

    #[test]
    fn team_land_rpc_offloads_snapshot_and_conflicts_off_ui_thread_and_revalidates() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            )
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-app-5d7-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj, &["config", k, v]);
        }
        std::fs::write(proj.join("main.rs"), "fn main() {}\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);

        let mut st = Store::default();
        let pid = st.add_project("p", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(sid, "/swarm ship feature").is_some());
        let swarm_id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        let swarm_dir = app.swarm.engines[&swarm_id].dir.clone();

        app.with_engine(&swarm_id, |e, this| {
            e.handle_inprocess(
                COORDINATOR,
                &serde_json::json!({
                    "action": "add",
                    "name": "writer",
                    "workspace": "copy",
                    "start": "on_mention",
                    "brief": "Implement change"
                }),
                this,
            )
            .unwrap()
        })
        .unwrap();
        let writer_sid = app.swarm.engines[&swarm_id]
            .roster
            .get("writer")
            .unwrap()
            .spec
            .session_id;
        let writer_cwd = app.store.session(writer_sid).unwrap().cwd.clone().unwrap();
        std::fs::write(
            writer_cwd.join("main.rs"),
            "fn main() { println!(\"ok\"); }\n",
        )
        .unwrap();

        let (tx, mut rx) = tokio::sync::oneshot::channel();
        crate::swarm::inprocess::enqueue_rpc_for_test(crate::swarm::inprocess::SwarmRpc {
            dir: swarm_dir.clone(),
            actor: COORDINATOR.into(),
            args: serde_json::json!({"action": "land", "name": "writer"}),
            reply: tx,
        });

        app.swarm_pump(&[], true);
        assert!(
            matches!(
                rx.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            ),
            "team land must be offloaded off the UI thread on first pump"
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let reply = loop {
            app.swarm_pump(&[], false);
            match rx.try_recv() {
                Ok(res) => break res,
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for offloaded team land RPC"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    panic!("team land RPC channel closed unexpectedly")
                }
            }
        }
        .expect("offloaded team land should succeed");
        assert!(
            reply.contains("Asked the person to integrate @writer's work"),
            "{reply}"
        );
        assert_eq!(app.swarm.engines[&swarm_id].lands_asked().len(), 1);

        // State changed while off-thread (`stopped = true`) -> re-validation rejects without Control::Land.
        app.with_engine(&swarm_id, |e, this| {
            e.handle_inprocess(
                COORDINATOR,
                &serde_json::json!({
                    "action": "add",
                    "name": "writer2",
                    "workspace": "copy",
                    "start": "on_mention",
                    "brief": "Second change"
                }),
                this,
            )
            .unwrap()
        })
        .unwrap();
        let writer2_sid = app.swarm.engines[&swarm_id]
            .roster
            .get("writer2")
            .unwrap()
            .spec
            .session_id;
        let writer2_cwd = app.store.session(writer2_sid).unwrap().cwd.clone().unwrap();
        std::fs::write(
            writer2_cwd.join("main.rs"),
            "fn main() { println!(\"v2\"); }\n",
        )
        .unwrap();

        let (tx2, mut rx2) = tokio::sync::oneshot::channel();
        crate::swarm::inprocess::enqueue_rpc_for_test(crate::swarm::inprocess::SwarmRpc {
            dir: swarm_dir.clone(),
            actor: COORDINATOR.into(),
            args: serde_json::json!({"action": "land", "name": "writer2"}),
            reply: tx2,
        });
        app.swarm_pump(&[], true);
        assert!(matches!(
            rx2.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        app.swarm.engines.get_mut(&swarm_id).unwrap().meta.stopped = true;
        let deadline = Instant::now() + Duration::from_secs(10);
        let err2 = loop {
            app.swarm_pump(&[], false);
            match rx2.try_recv() {
                Ok(res) => break res.unwrap_err(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for revalidated team land RPC"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                    panic!("second team land RPC channel closed unexpectedly")
                }
            }
        };
        assert!(err2.contains("stopped"), "{err2}");
        assert_eq!(app.swarm.engines[&swarm_id].lands_asked().len(), 1);

        crate::swarm::inprocess::evict_swarm(&swarm_dir);
        let _ = std::fs::remove_dir_all(base);
    }
}
