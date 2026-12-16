use super::*;

pub fn spawn(req: RunRequest) -> RunHandle {
    let (handle, sub) = pair();
    route(move || {
        let mut sub = sub;
        if req.kind == AgentKind::Mock {
            mock(&req, &sub.tx);
            sub.finished = true;
        } else if let Err(e) = check_images(&req.cwd, &prompt_text(&req)) {
            sub.say(AgentEvent::Error(e));
            sub.finish(Some(0));
        } else {
            open(req.clone(), HostMsg::Prompt { req, sub });
        }
    });
    handle
}

/// O que vai para o motor da conversa: para o vivo dela, ou abre um. Uma mensagem com provedor ou
/// quadro diferentes (ou modelo sem troca ao vivo, ou `slim.toml` mudado sem job rodando) fecha o
/// motor antigo antes, e o novo abre o mesmo arquivo de sessão; `/compact`, `!` e os comandos vão
/// para o motor vivo como ele estiver. Nunca ficam dois motores vivos na mesma sessão.
pub(super) fn open(mut base: RunRequest, mut msg: HostMsg) {
    let key = EngineKey::of(&base);
    let config = config_stamp(&base.cwd);
    let prompt = matches!(msg, HostMsg::Prompt { .. });
    let needs_current_engine = matches!(msg, HostMsg::Prompt { .. } | HostMsg::Compact { .. });
    let prewarm = matches!(msg, HostMsg::Prewarm);
    // Um comando sem execução não tira o motor da conta dos parados.
    let runs = !matches!(
        msg,
        HostMsg::Command { .. } | HostMsg::Mode(_) | HostMsg::Prewarm | HostMsg::PrewarmSwitch(_)
    );
    let Some(id) = base.resume.clone() else {
        if prewarm {
            // Mantém no máximo 1 motor reserva quente por projeto para chats novos,
            // eliminando o cold start do runtime embarcado quando o usuário envia o 1º prompt.
            let canonical_cwd = canonical_path(&base.cwd);
            let probe = {
                let pool = lock(&POOL);
                if pool.values().any(|e| {
                    e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && serves_prompt(e, &key, config)
                }) {
                    return;
                }
                let mut need_cmd = false;
                let mut need_cross = false;
                let mut has_candidate = false;
                for e in pool.values() {
                    if e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && e.key.board == key.board
                        && !e.no_login
                        && !keeps_old_key(e)
                        && e.config == config
                        && !e.stale
                    {
                        has_candidate = true;
                        if e.key.provider != key.provider
                            || e.key.model != key.model
                            || e.key.effort != key.effort
                        {
                            need_cmd = true;
                            if e.key.provider != key.provider {
                                need_cross = true;
                            }
                        }
                    }
                }
                has_candidate.then_some((need_cmd, need_cross))
            };
            let (has_cmd, allow_cross) = match probe {
                Some((need_cmd, need_cross)) => {
                    let has_cmd = if need_cmd {
                        live_model_command(&key.provider, &key.model, &key.effort).is_some()
                    } else {
                        false
                    };
                    let allow_cross = has_cmd
                        && need_cross
                        && cross_provider_live_switch_supported(&key.provider);
                    (has_cmd, allow_cross)
                }
                None => (false, false),
            };
            {
                let mut pool = lock(&POOL);
                if pool.values().any(|e| {
                    e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && serves_prompt(e, &key, config)
                }) {
                    return;
                }
                if let Some(e) = pool.values_mut().find(|e| {
                    e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && can_live_switch_model_with_cmd(e, &key, config, has_cmd, allow_cross)
                }) && send_host(e, HostMsg::PrewarmSwitch(Box::new(key.clone()))).is_ok()
                {
                    return;
                }
                let mut closed = false;
                for e in pool.values_mut() {
                    if e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                    {
                        close_entry(e);
                        closed = true;
                    }
                }
                if closed {
                    recount_jobs(&pool);
                }
                let reserved = reserve_entry(&mut pool, &base, &key, config, &None, canonical_cwd);
                drop(pool);
                spawn_reserved_host(reserved, base, HostMsg::Prewarm, key, config, None);
            }
            return;
        }
        if prompt {
            let probe = {
                let mut pool = lock(&POOL);
                // Fast path: reuse an already matching standby without touching catalog/auth disk I/O.
                if let Some(e) = pool.values_mut().find(|e| {
                    e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && serves_prompt(e, &key, config)
                }) {
                    match send_host(e, msg) {
                        Ok(()) => {
                            e.standby_claimed = true;
                            e.pending_key = base.local_session_key.clone();
                            e.idle_since = None;
                            return;
                        }
                        Err(m) => msg = *m,
                    }
                }
                let mut need_cmd = false;
                let mut need_cross = false;
                let mut has_candidate = false;
                for e in pool.values() {
                    if e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && e.key.board == key.board
                        && !e.no_login
                        && !keeps_old_key(e)
                        && ((e.config == config && !e.stale)
                            || e.jobs > 0
                            || e.subagents > 0
                            || e.shell_notes)
                    {
                        has_candidate = true;
                        if e.key.provider != key.provider
                            || e.key.model != key.model
                            || e.key.effort != key.effort
                        {
                            need_cmd = true;
                            if e.key.provider != key.provider {
                                need_cross = true;
                            }
                        }
                    }
                }
                has_candidate.then_some((need_cmd, need_cross))
            };
            if let Some((need_cmd, need_cross)) = probe {
                let has_cmd = if need_cmd {
                    live_model_command(&key.provider, &key.model, &key.effort).is_some()
                } else {
                    false
                };
                let allow_cross =
                    has_cmd && need_cross && cross_provider_live_switch_supported(&key.provider);
                let mut pool = lock(&POOL);
                if let Some(e) = pool.values_mut().find(|e| {
                    e.tx.is_some()
                        && e.session.is_none()
                        && !e.standby_claimed
                        && e.cwd == base.cwd
                        && (serves_prompt(e, &key, config)
                            || can_live_switch_model_with_cmd(
                                e,
                                &key,
                                config,
                                has_cmd,
                                allow_cross,
                            ))
                }) {
                    match send_host(e, msg) {
                        Ok(()) => {
                            e.standby_claimed = true;
                            e.pending_key = base.local_session_key.clone();
                            e.idle_since = None;
                            return;
                        }
                        Err(m) => msg = *m,
                    }
                }
            }
            return host(base, msg, key, config, None);
        }
        return msg
            .refuse("Esta conversa ainda não tem uma sessão do Slim: mande uma mensagem antes.");
    };
    let canonical_cwd = canonical_path(&base.cwd);
    let until = Instant::now() + HANDOFF_WAIT;
    let mut cached_has_cmd: Option<bool> = None;
    let mut cached_allow_cross: Option<bool> = None;
    loop {
        let waits: Vec<Arc<DoneSignal>> = {
            let mut pool = lock(&POOL);
            let mine =
                |e: &HostEntry| e.cwd == base.cwd && e.session.as_deref() == Some(id.as_str());
            // O motor vivo da conversa vem antes de um que ainda está fechando.
            if let Some(e) = pool.values_mut().find(|e| e.tx.is_some() && mine(e)) {
                if prewarm {
                    return;
                }
                let changed = e.config != config;
                let stale_cmd = matches!(msg, HostMsg::Command { base: Some(_), .. })
                    && e.stale
                    && e.jobs == 0
                    && e.subagents == 0
                    && !e.shell_notes;
                let serves = serves_prompt(e, &key, config);
                let live_model = if prompt && !serves {
                    let target_changed = e.key.provider != key.provider
                        || e.key.model != key.model
                        || e.key.effort != key.effort;
                    let cross_provider = e.key.provider != key.provider;
                    if target_changed && cached_has_cmd.is_none() {
                        drop(pool);
                        let has_cmd =
                            live_model_command(&key.provider, &key.model, &key.effort).is_some();
                        cached_has_cmd = Some(has_cmd);
                        if has_cmd && cross_provider {
                            cached_allow_cross =
                                Some(cross_provider_live_switch_supported(&key.provider));
                        }
                        continue;
                    }
                    if target_changed
                        && cross_provider
                        && cached_has_cmd == Some(true)
                        && cached_allow_cross.is_none()
                    {
                        drop(pool);
                        cached_allow_cross =
                            Some(cross_provider_live_switch_supported(&key.provider));
                        continue;
                    }
                    can_live_switch_model_with_cmd(
                        e,
                        &key,
                        config,
                        cached_has_cmd.unwrap_or(false),
                        cached_allow_cross.unwrap_or(false),
                    )
                } else {
                    false
                };
                if (!needs_current_engine && !stale_cmd) || serves || live_model {
                    if prompt && changed && e.refreshed != Some(config) {
                        // O motor fica: o MCP relê a configuração já; o resto, quando ele reabrir.
                        e.refreshed = Some(config);
                        if let Some(c) = &e.commands {
                            let _ = c.send(UiCommand::McpRefresh);
                        }
                        if let Some(sub) = msg.sub() {
                            sub.say(AgentEvent::Raw(if e.jobs > 0 || e.subagents > 0 {
                                "O slim.toml mudou: o MCP desta conversa foi recarregado; o resto da configuração vale quando os comandos e subagentes ativos terminarem.".into()
                            } else {
                                "O slim.toml mudou: o MCP desta conversa foi recarregado; o resto da configuração vale a partir da próxima mensagem.".into()
                            }));
                        }
                    }
                    match send_host(e, msg) {
                        Ok(()) => {
                            if runs {
                                e.idle_since = None;
                            }
                            return;
                        }
                        // O motor já tinha saído: a mensagem volta e abre outro.
                        Err(m) => msg = *m,
                    }
                } else if let Some(sub) = msg.sub() {
                    // Os jobs e a saída do `!` são do motor: somem com ele (no terminal o /model troca
                    // no motor vivo).
                    let why = if e.key.board != key.board {
                        match (&e.key.board, &key.board) {
                            (None, Some(_)) => "O modo Swarm reabriu o Slim desta conversa",
                            (Some(_), None) => {
                                "A saída do modo Swarm reabriu o Slim desta conversa"
                            }
                            (Some(_), Some(_)) => "O novo Swarm reabriu o Slim desta conversa",
                            (None, None) => {
                                "A troca de modelo, esforço ou provedor reabriu o Slim desta conversa"
                            }
                        }
                    } else if e.key != key {
                        "A troca de modelo, esforço ou provedor reabriu o Slim desta conversa"
                    } else if e.no_login {
                        "O Slim desta conversa reabriu para usar o login do provedor"
                    } else if e.stale && !keeps_old_key(e) {
                        "A confiança ou configuração do projeto mudou e o Slim desta conversa reabriu com as novas definições"
                    } else {
                        "A chave de API do provedor mudou e o Slim desta conversa reabriu com a nova"
                    };
                    let n = e.jobs;
                    if n > 0 {
                        sub.say(AgentEvent::Raw(if n == 1 {
                            format!("{why}: o comando em segundo plano que rodava foi encerrado.")
                        } else {
                            format!(
                                "{why}: os {n} comandos em segundo plano que rodavam foram encerrados."
                            )
                        }));
                    }
                    let ns = e.subagents;
                    if ns > 0 {
                        sub.say(AgentEvent::Raw(if ns == 1 {
                            format!("{why}: o subagente ativo foi encerrado.")
                        } else {
                            format!("{why}: os {ns} subagentes ativos foram encerrados.")
                        }));
                    }
                    if e.shell_notes {
                        sub.say(AgentEvent::Raw(format!(
                            "{why}: a saída do último !comando não vai junto desta mensagem."
                        )));
                    }
                }
                close_entry(e);
                recount_jobs(&pool);
            }
            let waits: Vec<Arc<DoneSignal>> = pool
                .values()
                .filter(|e| mine(e))
                .map(|e| e.done.clone())
                .collect();
            if waits.is_empty() {
                // Uma mudança de modo sem motor vale na próxima mensagem, que abre um no modo dela.
                if matches!(msg, HostMsg::Mode(_)) {
                    return;
                }
                // Reserva o slot atomicamente sob `POOL` para impedir que duas threads abram
                // motores simultâneos sobre o mesmo arquivo de sessão (`PL-2`).
                let cold = if prompt { None } else { base.resume.take() };
                let reserved = reserve_entry(&mut pool, &base, &key, config, &cold, canonical_cwd);
                drop(pool);
                spawn_reserved_host(reserved, base, msg, key, config, cold);
                return;
            }
            waits
        };
        for done in &waits {
            let _ = done.wait_timeout(until.saturating_duration_since(Instant::now()));
        }
        if waits.iter().any(|d| !d.is_done()) {
            return msg.refuse(
                "O motor anterior desta conversa ainda está fechando; mande de novo daqui a pouco.",
            );
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct ReservedSlot {
    pub(super) id: u64,
    pub(super) done: Arc<DoneSignal>,
    pub(super) msgs: Receiver<HostMsg>,
    session: Option<String>,
}

pub(super) fn reserve_entry(
    pool: &mut BTreeMap<u64, HostEntry>,
    req: &RunRequest,
    key: &EngineKey,
    config: ConfigStamp,
    cold: &Option<String>,
    canonical_cwd: PathBuf,
) -> ReservedSlot {
    let id = NEXT_HOST.fetch_add(1, Ordering::Relaxed);
    let done = DoneSignal::new();
    let (tx, msgs) = channel();
    let session = cold.clone().or_else(|| req.resume.clone());
    pool.insert(
        id,
        HostEntry {
            tx: Some(tx),
            key: key.clone(),
            cwd: req.cwd.clone(),
            canonical_cwd,
            session: session.clone(),
            pending_key: req.local_session_key.clone(),
            config,
            done: done.clone(),
            ..HostEntry::default()
        },
    );
    ReservedSlot {
        id,
        done,
        msgs,
        session,
    }
}

fn spawn_reserved_host(
    slot: ReservedSlot,
    req: RunRequest,
    first: HostMsg,
    key: EngineKey,
    config: ConfigStamp,
    cold: Option<String>,
) {
    let ReservedSlot {
        id,
        done,
        msgs,
        session,
    } = slot;
    let done_on_fail = done.clone();
    if !route(move || {
        run_reserved_host(id, done, msgs, req, first, key, config, cold, session);
    }) {
        lock(&POOL).remove(&id);
        done_on_fail.mark_done();
    }
}

fn reserve_and_spawn(
    req: RunRequest,
    first: HostMsg,
    key: EngineKey,
    config: ConfigStamp,
    cold: Option<String>,
    canonical_cwd: PathBuf,
) {
    let slot = {
        let mut pool = lock(&POOL);
        reserve_entry(&mut pool, &req, &key, config, &cold, canonical_cwd)
    };
    spawn_reserved_host(slot, req, first, key, config, cold);
}

/// Abre um motor para o que chegou primeiro e passa a ser o dono dele até ele fechar. `cold`: a
/// sessão a retomar antes (o motor abriu sem mensagem).
pub(super) fn host(
    req: RunRequest,
    first: HostMsg,
    key: EngineKey,
    config: ConfigStamp,
    cold: Option<String>,
) {
    let canonical_cwd = canonical_path(&req.cwd);
    reserve_and_spawn(req, first, key, config, cold, canonical_cwd);
}

fn emit_recovery(msg: &HostMsg, why: &str) {
    if let Some(kind) = recovery_needed(why)
        && let Some(sub) = msg.sub()
    {
        sub.say(AgentEvent::NeedsRecovery(kind));
    }
}

fn bump_trust_epoch(cwd: &Path) {
    HUB_TRUST_EPOCH.fetch_add(1, Ordering::AcqRel);
    super::pool::mark_workspace_engines_stale(Some(cwd));
}

#[allow(clippy::too_many_arguments)]
fn run_reserved_host(
    id: u64,
    done: Arc<DoneSignal>,
    msgs: Receiver<HostMsg>,
    req: RunRequest,
    first: HostMsg,
    key: EngineKey,
    config: ConfigStamp,
    cold: Option<String>,
    session: Option<String>,
) {
    match start_engine(&req, config) {
        Ok((engine, subagent_gen)) => {
            let commands = engine.channels.commands.clone();
            let wake = engine.channels.wake.clone();
            let closed_early = {
                let mut pool = lock(&POOL);
                match pool.get_mut(&id) {
                    Some(e) if e.tx.is_some() => {
                        e.commands = Some(commands.clone());
                        e.wake = Some(wake.clone());
                        false
                    }
                    _ => true,
                }
            };
            if closed_early {
                first.refuse("O motor do Slim foi fechado antes de iniciar.");
                retire(id, &msgs, done, Some(engine), VecDeque::new());
                return;
            }
            if req.swarm.is_none()
                && let Some(cfg) = super::pool::latest_subagent_default_since(subagent_gen)
            {
                let _ = commands.send(UiCommand::SetSubagentDefault {
                    enabled: cfg.enabled,
                    provider: cfg.provider,
                    model: cfg.model,
                });
                wake.notify();
            }
            let mut h = Host {
                id,
                engine,
                msgs,
                done,
                cwd: req.cwd.clone(),
                session,
                pending_key: req.local_session_key.clone(),
                key,
                modes: Modes::new(mode_of(&req)),
                attached: Vec::new(),
                next_prompt: 0,
                next_shell: 0,
                pending: VecDeque::new(),
                peek_msg: Peek::Empty,
                peek_ctrl: Peek::Empty,
                peek_data: Peek::Empty,
                cancelled_runs: HashSet::new(),
                jobs: 0,
                subagents: 0,
                memory: Memory::default(),
                mcp_asked: false,
                in_flight_model: None,
                provider_ran: false,
            };
            h.serve(first, cold);
            h.close();
        }
        Err(e) => {
            // O Slim recusa retomar uma sessão com o fim cortado ou com trabalho por decidir: a
            // conversa oferece a recuperação (o `--recover` do terminal).
            emit_recovery(&first, &e);
            first.refuse(&e);
            retire(id, &msgs, done, None, VecDeque::new());
        }
    }
}

/// O que uma sessão que o Slim não retoma precisa (ver `recover_session`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// O fim do arquivo ficou cortado (o app ou o Slim fecharam no meio de uma gravação).
    Repair,
    /// Há trabalho que não terminou (uma ferramenta ou um pedido ao provedor em andamento): só
    /// continua abandonando esse trabalho, sem repetir o que ele fez.
    AbandonPending,
}

/// Reconhece as recusas do Slim ao retomar uma sessão que precisa do `--recover`.
pub fn recovery_needed(message: &str) -> Option<Recovery> {
    if message
        .contains("explicit decision for existing pending, claimed, or suspended durable work")
    {
        Some(Recovery::AbandonPending)
    } else if message.contains("resume requires explicit recovery") {
        Some(Recovery::Repair)
    } else {
        None
    }
}

/// O que um evento do motor diz da retomada da sessão `id` pelo `ResumeSession` (`restored`: o
/// Slim já confirmou a sessão).
#[derive(Debug, PartialEq)]
pub(super) enum Resume {
    /// A sessão foi retomada.
    Restored,
    /// O aviso que fecha a retomada.
    Closed,
    /// O Slim recusou (ou caiu): o motivo.
    Refused(String),
    /// Um aviso para a conversa (os da abertura do motor).
    Held(String),
    /// O resto, tratado como num motor parado.
    Other(UiEvent),
}

pub(super) fn resume_event(ev: UiEvent, id: &str, restored: bool) -> Resume {
    match ev {
        UiEvent::SessionRestored { session_id, .. } if session_id.0.as_ref() == id => {
            Resume::Restored
        }
        UiEvent::Notification { message } if message == RESUMED => Resume::Closed,
        UiEvent::Notification { message } if message.starts_with(JOB_WAKE) => {
            Resume::Other(UiEvent::Notification { message })
        }
        UiEvent::Notification { message } if !restored && resume_refused(&message) => {
            Resume::Refused(message)
        }
        UiEvent::Notification { message } => Resume::Held(message),
        UiEvent::FatalError { message, .. } => Resume::Refused(message),
        UiEvent::RunFailed {
            run_id: None,
            message,
        } if !restored => Resume::Refused(message),
        UiEvent::RunFailed {
            run_id: None,
            message,
        } => Resume::Held(message),
        // Outra sessão no lugar desta (não deveria acontecer): é recusa, nunca a sessão nova.
        UiEvent::SessionSnapshot { .. } | UiEvent::SessionRestored { .. } if !restored => {
            Resume::Refused(SESSION_FORKED.into())
        }
        other => Resume::Other(other),
    }
}

/// Recusa do Slim a um `ResumeSession` (inclusive as que pedem a recuperação).
pub(super) fn resume_refused(message: &str) -> bool {
    RESUME_REFUSALS.iter().any(|r| message.starts_with(r)) || recovery_needed(message).is_some()
}

/// Aviso que o Slim manda sozinho a qualquer momento depois de abrir (o do MCP, quando as
/// conexões assentam): não responde ao que o app mandou.
pub(super) fn opening_notice(message: &str) -> bool {
    message
        .get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case("mcp"))
}

/// O `--recover` do Slim na sessão da conversa (`abandon`: também o `--abandon-pending`, que
/// encerra o trabalho pendente sem repetir; o que ele já fez fica sem verificação). Lê e grava o
/// arquivo da sessão: rode fora da thread da interface.
pub fn recover_session(cwd: &Path, session_id: &str, abandon: bool) -> Result<(), String> {
    let path = session_path(cwd, session_id)
        .ok_or_else(|| format!("id de sessão do Slim inválido: {session_id}"))?;
    let mut args = vec![
        "--headless".to_string(),
        "--recover".into(),
        path.to_string_lossy().into_owned(),
    ];
    if abandon {
        args.push("--abandon-pending".into());
    }
    let out = slim_cli::run_cli(args, "");
    if out.code == slim_cli::ExitCode::Success {
        Ok(())
    } else {
        let why = out.stderr.trim();
        Err(if why.is_empty() {
            out.stdout.trim().to_string()
        } else {
            why.to_string()
        })
    }
}

pub(super) struct UndoCheckpointEntry {
    pub(super) raw_root: PathBuf,
    pub(super) canonical_root: PathBuf,
    pub(super) cp: slim_core::checkpoint::TurnCheckpoint,
}

pub(super) static LAST_UNDO_CHECKPOINT: Mutex<Option<UndoCheckpointEntry>> = Mutex::new(None);
static LAST_CANON_CWD: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);

fn cached_canonical_cwd(cwd: &Path) -> PathBuf {
    {
        let cache = lock(&LAST_CANON_CWD);
        if let Some((raw, canon)) = cache.as_ref()
            && raw == cwd
        {
            return canon.clone();
        }
    }
    let canon = canonical_path(cwd);
    *lock(&LAST_CANON_CWD) = Some((cwd.to_path_buf(), canon.clone()));
    canon
}

fn store_undo_checkpoint(cwd: &Path, cp: slim_core::checkpoint::TurnCheckpoint) {
    let canonical_root = canonical_path(cwd);
    *lock(&LAST_UNDO_CHECKPOINT) = Some(UndoCheckpointEntry {
        raw_root: cwd.to_path_buf(),
        canonical_root,
        cp,
    });
}

/// Turnos já finalizados desta sessão do Slim, em ordem cronológica, com
/// informação sobre o checkpoint de disco de cada um.
pub fn session_turns(cwd: &Path, session_id: &str) -> Vec<slim_core::session::TurnInfo> {
    let Some(path) = session_path(cwd, session_id) else {
        return Vec::new();
    };
    slim_core::session::list_turns(&path)
        .unwrap_or_default()
        .into_iter()
        .filter(|turn| turn.terminal)
        .collect()
}

pub fn preview_turn_restore(
    cwd: &Path,
    cp: &slim_core::checkpoint::TurnCheckpoint,
) -> Result<slim_core::checkpoint::RestoreSummary, String> {
    slim_core::checkpoint::preview_restore(cwd, cp)
}

/// Cria uma bifurcação da sessão imediatamente antes do turno `first_seq`,
/// restaura o workspace se `restore_files` estiver ativo e houver checkpoint,
/// guarda o snapshot anterior para desfazer e devolve `(novo_session_id, prompt, summary)`.
pub fn rewind_turn(
    cwd: &Path,
    session_id: &str,
    first_seq: u64,
    restore_files: bool,
) -> Result<
    (
        String,
        String,
        Option<slim_core::checkpoint::RestoreSummary>,
    ),
    String,
> {
    let path = session_path(cwd, session_id)
        .ok_or_else(|| format!("id de sessão do Slim inválido: {session_id}"))?;
    let turns = slim_core::session::list_turns(&path)
        .map_err(|e| format!("Não foi possível ler os turnos da sessão: {e}"))?;
    let turn = turns
        .iter()
        .find(|t| t.first_seq == first_seq)
        .ok_or_else(|| "Turno não encontrado no histórico desta sessão.".to_string())?;
    if !turn.terminal {
        return Err("Este turno ainda não foi finalizado.".to_string());
    }
    let draft = slim_core::session::preflight_session(&path)
        .ok()
        .and_then(|preflight| {
            preflight.records.into_iter().find_map(|rec| match rec {
                slim_core::session::DurableRecord::Entry { seq, entry } if seq == first_seq => {
                    Some(entry.content)
                }
                _ => None,
            })
        })
        .unwrap_or_else(|| turn.prompt.clone());

    let stamp = crate::store::now_ms();
    let mut forked_id: Option<String> = None;
    let mut forked_path: Option<PathBuf> = None;
    for attempt in 0..16u32 {
        let candidate = if attempt == 0 {
            format!("tui-rewind-{stamp}")
        } else {
            format!("tui-rewind-{stamp}-{attempt}")
        };
        match slim_core::session::fork_session_before_turn(&path, turn.index, &candidate) {
            Ok(child) => {
                forked_id = Some(candidate);
                forked_path = Some(child);
                break;
            }
            Err(slim_core::session::TurnError::Io(err))
                if err.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                continue;
            }
            Err(err) => return Err(format!("Falha ao voltar sessão: {err}")),
        }
    }
    let child_id =
        forked_id.ok_or_else(|| "Não foi possível gerar novo ID de sessão.".to_string())?;
    let child_path = forked_path.expect("forked path present");

    let summary = if restore_files {
        if let Some(cp) = turn.checkpoint.as_ref() {
            match slim_core::checkpoint::restore_turn_checkpoint(cwd, &child_id, cp) {
                Ok(summary) => {
                    if let Some(undo_cp) = summary.undo_checkpoint.clone() {
                        store_undo_checkpoint(cwd, undo_cp);
                    }
                    slim_core::checkpoint::prune_old_checkpoints(cwd, 40, 14);
                    Some(summary)
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&child_path);
                    return Err(format!("Falha ao restaurar arquivos: {err}"));
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    close_engine(cwd, session_id);
    Ok((child_id, draft, summary))
}

pub fn has_undo_rewind(cwd: &Path) -> bool {
    let target_canon = {
        let guard = lock(&LAST_UNDO_CHECKPOINT);
        let Some(entry) = guard.as_ref() else {
            return false;
        };
        if entry.raw_root == cwd || entry.canonical_root == cwd {
            return true;
        }
        entry.canonical_root.clone()
    };
    cached_canonical_cwd(cwd) == target_canon
}

pub fn undo_last_rewind(cwd: &Path) -> Result<slim_core::checkpoint::RestoreSummary, String> {
    let cwd_canon = canonical_path(cwd);
    let entry = {
        let mut guard = lock(&LAST_UNDO_CHECKPOINT);
        match guard.take() {
            Some(e)
                if e.raw_root == cwd
                    || e.canonical_root == cwd
                    || e.canonical_root == cwd_canon =>
            {
                Some(e)
            }
            other => {
                *guard = other;
                None
            }
        }
    };
    let Some(entry) = entry else {
        return Err("Nenhum rewind recente no disco para desfazer neste projeto.".to_string());
    };
    match slim_core::checkpoint::restore_turn_checkpoint(cwd, "undo", &entry.cp) {
        Ok(summary) => {
            if let Some(next_undo) = summary.undo_checkpoint.clone() {
                store_undo_checkpoint(&entry.raw_root, next_undo);
            }
            Ok(summary)
        }
        Err(err) => {
            *lock(&LAST_UNDO_CHECKPOINT) = Some(entry);
            Err(err)
        }
    }
}

pub(super) fn start_engine(req: &RunRequest, config: ConfigStamp) -> Result<(Engine, u64), String> {
    let stamp = hub_config_stamp_u64(config);
    let trust_epoch = HUB_TRUST_EPOCH.load(Ordering::Acquire);
    let (subagent_gen, subagent_cfg) = super::pool::snapshot_subagent_default();
    let mut extras = slim_cli::EmbeddedRuntimeExtras {
        // Pure ReadOnly sessions rarely mutate; avoid carrying write/patch/shell
        // tool schemas on every turn while keeping Plan/Auto/Code cache-stable.
        stable_tool_envelope: Some(req.autonomy != Autonomy::ReadOnly),
        cache_keep_alive: Some(true),
        // A conversa é desenhada pelo app a partir do próprio histórico.
        skip_restored_transcript: true,
        shared_mcp: crate::project_hub::shared_mcp(&req.cwd, stamp, trust_epoch),
        shared_code_intelligence: crate::project_hub::shared_code_intelligence(
            &req.cwd,
            stamp,
            trust_epoch,
        ),
        external_code_intelligence_managed: true,
        disable_subagents: req.swarm.is_some(),
        subagent_default: req.swarm.is_none().then_some(subagent_cfg),
        ..Default::default()
    };
    if let Some(sw) = req.swarm.as_ref()
        && let Some((dir, member)) = swarm_dir_member(sw)
    {
        extras
            .in_process_mcp
            .push(crate::swarm::inprocess::mcp_server(dir, member));
        extras.readonly_mcp_allowlist.push(sw.server.clone());
    }
    // O `--prompt` não vai como mensagem: ela segue pelo `PreparePrompt`, como no terminal.
    let started = build_args(req, None).and_then(|args| {
        slim_cli::spawn_embedded_runtime_deferred_with_extras(args, req.cwd.clone(), extras)
            .map_err(|e| e.to_string())
    });
    let (runtime, channels, _) = started.map_err(|e| format!("O Slim não iniciou: {e}"))?;
    #[cfg(test)]
    ENGINES_STARTED.fetch_add(1, Ordering::Relaxed);
    Ok((
        Engine {
            channels,
            #[cfg(not(test))]
            _runtime: runtime,
            #[cfg(test)]
            _runtime: Some(runtime),
        },
        subagent_gen,
    ))
}

/// Fim de um motor: ninguém mais acha ele, as filas e o runtime caem, e o que chegou enquanto ele
/// fechava abre outro motor.
pub(super) fn retire(
    id: u64,
    msgs: &Receiver<HostMsg>,
    done: Arc<DoneSignal>,
    engine: Option<Engine>,
    mut left: VecDeque<HostMsg>,
) {
    {
        let mut pool = lock(&POOL);
        if let Some(e) = pool.get_mut(&id) {
            e.tx = None;
            e.idle_since = None;
        }
        recount_jobs(&pool);
        // Sob a trava: quem manda também manda sob ela, então nada chega depois disto.
        while let Ok(m) = msgs.try_recv() {
            left.push_back(m);
        }
    }
    drop(engine);
    {
        let mut pool = lock(&POOL);
        pool.remove(&id);
        recount_jobs(&pool);
    }
    done.mark_done();
    if !left.is_empty() {
        route(move || {
            for m in left {
                if let Some(base) = m.base().cloned() {
                    open(base, m);
                }
            }
        });
    }
}

/// O que o motor guarda de uma mensagem para a outra (a conversa é a mesma).
pub(super) fn should_omit_idle_notification(message: &str) -> bool {
    message.starts_with(JOB_WAKE)
        || message == RESUMED
        || message.starts_with(MODEL_APPLIED_PREFIX)
        || super::project::is_job_completed_toast(message)
        || super::project::is_routine_context_prune_notice(message)
}

#[derive(Default)]
pub(super) struct Memory {
    pub(super) last_todos: Option<String>,
    pub(super) todo_steps: u64,
    pub(super) next_page: u64,
    pub(super) context: (u64, u64),
}

pub(super) struct Host {
    id: u64,
    engine: Engine,
    msgs: Receiver<HostMsg>,
    done: Arc<DoneSignal>,
    cwd: PathBuf,
    session: Option<String>,
    pending_key: Option<String>,
    key: EngineKey,
    /// O modo do motor (o confirmado, o pedido e o que a conversa quer).
    modes: Modes,
    /// Imagens que o Slim tem anexadas para a próxima mensagem (de uma que não chegou a ir).
    attached: Vec<String>,
    /// Números das mensagens (`PromptAdmission`) e dos comandos "!" mandados a este motor.
    next_prompt: u64,
    next_shell: u64,
    /// Mensagens que chegaram com outra execução em curso: vão quando ela acabar.
    pending: VecDeque<HostMsg>,
    /// Eventos e mensagens pré-lidos durante `wait_armed_timeout` (nunca descartados entre fases).
    peek_msg: Peek<HostMsg>,
    peek_ctrl: Peek<UiEvent>,
    peek_data: Peek<UiEvent>,
    /// Execuções cujo `RunCancelled` na fila de controle ultrapassou o `RunStarted` na fila de dados.
    cancelled_runs: HashSet<u64>,
    jobs: usize,
    subagents: usize,
    memory: Memory,
    /// A pessoa pediu a lista dos servidores MCP (`/mcp`): a próxima vai para a conversa.
    mcp_asked: bool,
    /// Troca ao vivo de modelo/esforço/provedor já enviada ao Slim e ainda sem resposta final
    /// (sobrevive a cancelamento no portão ou timeout até `ModelChanged`/`EffortChanged`/recusa).
    in_flight_model: Option<PendingModel>,
    /// Houve solicitação ao provedor desde a última vez que o motor entrou em repouso (`PL-8`).
    provider_ran: bool,
}

enum InFlightOutcome {
    None,
    Progressed,
    Confirmed,
    Busy,
    Refused(PendingModel),
}

/// O modo do motor: o que o Slim confirmou (`ModeChanged`), o último `SetMode` mandado e ainda
/// sem confirmação, e o que a conversa quer (vale quando o motor está parado).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Modes {
    pub(super) now: OperatingMode,
    pub(super) sent: Option<OperatingMode>,
    pub(super) want: Option<OperatingMode>,
}

impl Modes {
    pub(super) fn new(now: OperatingMode) -> Self {
        Modes {
            now,
            sent: None,
            want: None,
        }
    }

    /// O Slim confirmou um modo.
    pub(super) fn confirmed(&mut self, mode: OperatingMode) {
        self.now = mode;
        if self.sent == Some(mode) {
            self.sent = None;
        }
    }

    /// Algo vai rodar em `want` (uma mensagem, um comando): o `SetMode` a mandar antes, se o motor
    /// está (ou pode estar, com outro pedido no caminho) em outro modo. O canal é FIFO.
    pub(super) fn switch_for(&mut self, want: OperatingMode) -> Option<UiCommand> {
        self.want = Some(want);
        (want != self.now || self.sent.is_some()).then(|| {
            self.sent = Some(want);
            UiCommand::SetMode(want)
        })
    }

    /// Motor parado: o `SetMode` para o modo que a conversa quer, se ele está em outro e nada está
    /// no caminho.
    pub(super) fn sync(&mut self) -> Option<UiCommand> {
        let want = self.want?;
        (want != self.now && self.sent.is_none()).then(|| {
            self.sent = Some(want);
            UiCommand::SetMode(want)
        })
    }

    /// O pedido não vale mais (o Slim recusou, ocupado, ou o motor voltou a ficar parado depois de
    /// uma execução): nada no caminho.
    pub(super) fn settled(&mut self) {
        self.sent = None;
    }
}

/// Uma execução em curso no motor.
pub(super) struct Run {
    pub(super) sub: Option<Sub>,
    pub(super) st: State,
    /// A mensagem mandada ao Slim: volta a ir se ele estava ocupado com uma execução que começou
    /// sozinho (ver `State::busy`).
    pub(super) sent: Option<RunRequest>,
    /// Mensagem da pessoa que espera uma execução que o motor começou sozinho: vai quando ela
    /// acabar, e quem mandou recebe o resto dela.
    pub(super) after: Option<RunRequest>,
    /// `after` foi escrita com essa execução à vista: se ela for parada, a mensagem volta para a
    /// fila do app em vez de sumir.
    pub(super) queued: bool,
    pub(super) cancel_at: Option<Instant>,
    /// A parada não foi confirmada a tempo e não há job: quando desistir e fechar o motor.
    pub(super) close_at: Option<Instant>,
    pub(super) cancel_sent: bool,
    /// Pedido de parada mandado antes de a execução começar (o Slim larga a preparação).
    pub(super) early_cancel: bool,
    /// A parada estourou `STOP_GRACE` e desconectou a UI: novas mensagens não podem se juntar a ela.
    pub(super) detached: bool,
}

impl Run {
    pub(super) fn new(sub: Sub, st: State) -> Self {
        Run {
            sub: Some(sub),
            st,
            sent: None,
            after: None,
            queued: false,
            cancel_at: None,
            close_at: None,
            cancel_sent: false,
            early_cancel: false,
            detached: false,
        }
    }
}

pub(super) enum Next {
    Idle,
    Close,
}

/// Intervalo mínimo entre `agent::wake()` consecutivos quando chegam apenas eventos transitórios
/// de passos internos de uma célula `codemode`/`batch_code` (ex.: rajada `Promise.all`).
pub(super) const STEP_WAKE_COALESCE: Duration = Duration::from_millis(32);

/// Coalesce wakeups de tela durante rajadas de passos internos de uma célula CodeMode sem atrasar
/// eventos visíveis de resposta, diff, erro ou conclusão da célula.
#[derive(Default)]
pub(super) struct StepWakeCoalescer {
    active_cells: HashSet<String>,
    last_wake: Option<Instant>,
    pending_at: Option<Instant>,
}

impl StepWakeCoalescer {
    fn is_active_cell_child(&self, child_id: &str) -> bool {
        let Some((head, _seq)) = child_id.rsplit_once(':') else {
            return false;
        };
        self.active_cells.iter().any(|parent_id| {
            head == parent_id
                || head
                    .strip_suffix(parent_id.as_str())
                    .is_some_and(|prefix| prefix.ends_with(':'))
        })
    }

    pub(super) fn reset_cells(&mut self) {
        self.active_cells.clear();
    }

    pub(super) fn next_deadline(&self, now: Instant) -> Option<Duration> {
        self.pending_at.map(|at| at.saturating_duration_since(now))
    }

    pub(super) fn observe_and_should_wake(&mut self, events: &[AgentEvent], now: Instant) -> bool {
        let mut any_visible = false;
        let mut urgent = false;
        for ev in events {
            match ev {
                AgentEvent::Beat => {}
                AgentEvent::ToolStart { id, name, .. } => {
                    any_visible = true;
                    if name.eq_ignore_ascii_case("codemode")
                        || name.eq_ignore_ascii_case("batch_code")
                    {
                        if !id.is_empty() {
                            self.active_cells.insert(id.clone());
                        }
                        urgent = true;
                    } else if !self.is_active_cell_child(id) {
                        urgent = true;
                    }
                }
                AgentEvent::ToolSource { id, .. } => {
                    any_visible = true;
                    if !self.active_cells.contains(id) {
                        urgent = true;
                    }
                }
                AgentEvent::ToolEnd { id, is_error, .. } => {
                    any_visible = true;
                    if self.active_cells.remove(id) || *is_error || !self.is_active_cell_child(id) {
                        urgent = true;
                    }
                }
                _ => {
                    any_visible = true;
                    urgent = true;
                }
            }
        }
        if !any_visible {
            if self.pending_at.is_some_and(|at| now >= at) {
                self.pending_at = None;
                self.last_wake = Some(now);
                return true;
            }
            return false;
        }
        if let Some(last) = self.last_wake
            && !urgent
            && now.saturating_duration_since(last) < STEP_WAKE_COALESCE
        {
            self.pending_at.get_or_insert(last + STEP_WAKE_COALESCE);
            return false;
        }
        self.pending_at = None;
        self.last_wake = Some(now);
        true
    }
}

pub(super) fn coalesce_deltas(out: &mut Vec<AgentEvent>) {
    if out.len() < 2 {
        return;
    }
    let mut merged: Vec<AgentEvent> = Vec::with_capacity(out.len());
    for ev in out.drain(..) {
        match (merged.last_mut(), ev) {
            (Some(AgentEvent::TextDelta(prev)), AgentEvent::TextDelta(next)) => {
                prev.push_str(&next)
            }
            (Some(AgentEvent::ThinkingDelta(prev)), AgentEvent::ThinkingDelta(next)) => {
                prev.push_str(&next)
            }
            (Some(AgentEvent::Beat), AgentEvent::Beat) => {}
            (
                Some(AgentEvent::Context { used, window }),
                AgentEvent::Context {
                    used: nu,
                    window: nw,
                },
            ) => {
                *used = nu;
                if nw > 0 {
                    *window = nw;
                }
            }
            (
                Some(AgentEvent::ToolSource {
                    id: prev_id,
                    input: prev_in,
                }),
                AgentEvent::ToolSource {
                    id: next_id,
                    input: next_in,
                },
            ) if *prev_id == next_id => {
                *prev_in = next_in;
            }
            (_, ev) => merged.push(ev),
        }
    }
    *out = merged;
}

impl Host {
    fn state(&self) -> State {
        let m = &self.memory;
        State {
            tools: ToolsState {
                last_todos: m.last_todos.clone(),
                todo_steps: m.todo_steps,
                next_page: m.next_page,
                ..ToolsState::default()
            },
            usage: UsageState {
                context: m.context,
                ..UsageState::default()
            },
            ..State::default()
        }
    }

    fn remember(&mut self, st: &State) {
        self.memory = Memory {
            last_todos: st.tools.last_todos.clone(),
            todo_steps: st.tools.todo_steps,
            next_page: st.tools.next_page,
            context: st.usage.context,
        };
    }

    fn serve(&mut self, first: HostMsg, cold: Option<String>) {
        // Aberto sem mensagem para um `/compact`, um `!`, prewarm ou um comando: retoma a sessão
        // antes e só atende depois que o Slim confirmar. Retomada recusada não atende nada: sem a
        // sessão, o Slim abriria uma nova, calado, e a conversa seguiria sem o histórico.
        if let Some(id) = cold
            && let Err(why) = self.resume_cold(&id)
        {
            emit_recovery(&first, &why);
            first.refuse(&why);
            return;
        }
        let mut run = match self.answer(first) {
            // Um comando ou prewarm: o motor fica parado esperando a próxima mensagem.
            None => None,
            Some(first) => match self.begin(first, true) {
                Some(r) => Some(r),
                None => return,
            },
        };
        loop {
            let mut r = match run.take() {
                Some(r) => r,
                None => match self.idle() {
                    Some(r) => r,
                    None => return,
                },
            };
            if let Next::Close = self.drive(&mut r) {
                return;
            }
        }
    }

    fn close(self) {
        let Host {
            id,
            cwd,
            session,
            pending_key,
            engine,
            msgs,
            done,
            mut pending,
            peek_msg,
            ..
        } = self;
        if let Peek::Item(m) = peek_msg {
            pending.push_front(m);
        }
        clear_live_subagents(&cwd, session.as_deref(), pending_key.as_deref());
        if session.is_none() {
            clear_live_context(&cwd, pending_key.as_deref());
        }
        retire(id, &msgs, done, Some(engine), pending);
    }

    /// Retoma a sessão `id` no motor que abriu sem mensagem e espera o Slim confirmar: o
    /// `SessionRestored` dela e, logo depois, o aviso que fecha a retomada (assim nenhum aviso da
    /// abertura cai no que vem depois). Os avisos que chegaram na espera vão para a conversa.
    /// `Err`: o motivo (a recusa do Slim, a queda do motor ou o prazo).
    fn resume_cold(&mut self, id: &str) -> Result<(), String> {
        const LOST: &str = "O Slim encerrou antes de retomar a sessão desta conversa.";
        if self
            .engine
            .channels
            .commands
            .send(UiCommand::ResumeSession { id: id.to_string() })
            .is_err()
        {
            return Err(LOST.into());
        }
        let refused = |why: String| format!("O Slim não retomou a sessão desta conversa: {why}");
        let until = Instant::now() + RESUME_WAIT;
        let mut restored: Option<Instant> = None;
        let mut held: Vec<String> = Vec::new();
        loop {
            loop {
                match self.peek_msg.next(&self.msgs) {
                    Ok(HostMsg::Shutdown) | Err(TryRecvError::Disconnected) => {
                        return Err(LOST.into());
                    }
                    Ok(m) => self.pending.push_back(m),
                    Err(TryRecvError::Empty) => break,
                }
            }
            let ch = &self.engine.channels;
            let mut events: Vec<UiEvent> = Vec::new();
            let mut dead = loop {
                match self.peek_ctrl.next(&ch.events) {
                    Ok(ev) => events.push(ev),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            dead |= loop {
                match self.peek_data.next(&ch.events_data) {
                    Ok(ev) => events.push(ev),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            if !events.is_empty() {
                ch.lane_space.notify_waiter();
            }
            let mut closed = false;
            for ev in events {
                match resume_event(ev, id, restored.is_some()) {
                    Resume::Restored => restored = Some(Instant::now()),
                    Resume::Closed => closed = true,
                    Resume::Refused(why) => return Err(refused(why)),
                    Resume::Held(text) => held.push(text),
                    Resume::Other(ev) => {
                        let _ = self.handle_session_ui_event(ev, false);
                    }
                }
            }
            let settled = restored.is_some_and(|at| closed || at.elapsed() > RESUMED_WAIT);
            if settled {
                for text in held {
                    if should_omit_idle_notification(&text) {
                        continue;
                    }
                    if is_trust_changed(&text) {
                        bump_trust_epoch(&self.cwd);
                    }
                    self.notice(Notice::Text {
                        text,
                        is_error: false,
                    });
                }
                return Ok(());
            }
            if dead {
                return Err(held.pop().map_or_else(|| LOST.to_string(), refused));
            }
            let now = Instant::now();
            if now > until {
                return Err(held.pop().map_or_else(
                    || {
                        "O Slim não confirmou a tempo a retomada da sessão desta conversa."
                            .to_string()
                    },
                    refused,
                ));
            }
            let wait_for = restored.map_or_else(
                || until.saturating_duration_since(now).min(DRIVE_WAIT_MAX),
                |at| {
                    (at + RESUMED_WAIT)
                        .saturating_duration_since(now)
                        .min(DRIVE_DEADLINE_CAP)
                },
            );
            if !wait_for.is_zero() {
                self.wait_channels(wait_for, true);
            }
        }
    }

    fn wait_channels(&mut self, wait_for: Duration, probe_data: bool) {
        let ch = &self.engine.channels;
        let _ = ch.wake.wait_armed_timeout(wait_for, || {
            self.peek_msg.probe(&self.msgs)
                || self.peek_ctrl.probe(&ch.events)
                || (probe_data && self.peek_data.probe(&ch.events_data))
        });
    }

    fn entry<R>(&self, f: impl FnOnce(&mut HostEntry) -> R) -> Option<R> {
        lock(&POOL).get_mut(&self.id).map(f)
    }

    /// Guarda os subagentes da conversa e quantos ainda trabalham: com algum vivo o motor não fecha.
    fn sync_pending_key(&mut self) {
        if self.session.is_none()
            && self.pending_key.is_none()
            && let Some(Some(key)) = self.entry(|e| e.pending_key.clone())
        {
            self.pending_key = Some(key);
        }
    }

    fn set_subagents(&mut self, list: Vec<SubagentInfo>) {
        let live = list.iter().filter(|s| s.status.is_active()).count();
        self.subagents = live;
        let synced_key = self.entry(|e| {
            e.subagents = live;
            e.pending_key.clone()
        });
        if self.pending_key.is_none()
            && let Some(Some(key)) = synced_key
        {
            self.pending_key = Some(key);
        }
        record_live_subagents(
            &self.cwd,
            self.session.as_deref(),
            self.pending_key.as_deref(),
            list,
        );
    }

    fn register(&mut self, session: String) {
        if self.session.as_deref() != Some(session.as_str()) {
            let local_pending = self.pending_key.take();
            let old_key = self
                .entry(|e| {
                    let old = e.pending_key.take().or(local_pending).unwrap_or_default();
                    e.session = Some(session.clone());
                    e.standby_claimed = false;
                    old
                })
                .unwrap_or_default();
            if SUBAGENTS_PRESENT.load(Ordering::Relaxed) > 0
                && promote_session_entry_from(
                    &mut lock(&LIVE_SUBAGENTS),
                    &self.cwd,
                    &old_key,
                    &session,
                )
            {
                crate::agent::wake();
            }
            if promote_session_entry_from(&mut lock(&LIVE_CONTEXT), &self.cwd, &old_key, &session) {
                crate::agent::wake();
            }
            self.session = Some(session);
        }
    }

    fn handle_session_ui_event(&mut self, ev: UiEvent, notify_mcp: bool) -> Option<UiEvent> {
        if let Some(upd) = ContextUpdate::from_ui_event(&ev) {
            let mut updates = vec![upd];
            if let UiEvent::UsageBreakdown {
                uncached_input_tokens,
                cache_read_tokens,
                cache_write_tokens,
                output_tokens,
                ..
            } = &ev
            {
                let used = uncached_input_tokens
                    .saturating_add(*cache_read_tokens)
                    .saturating_add(*cache_write_tokens)
                    .saturating_add(*output_tokens);
                if used > 0 {
                    updates.push(ContextUpdate::ContextTokens(used));
                }
            }
            self.sync_pending_key();
            let key = self.session.as_deref().or(self.pending_key.as_deref());
            update_live_context(&self.cwd, key, updates);
            return None;
        }
        match ev {
            UiEvent::JobsChanged { jobs } => self.set_jobs(&jobs),
            UiEvent::ModeChanged { mode } => self.modes.confirmed(mode),
            UiEvent::AttachmentsChanged { labels } => self.attached = labels,
            UiEvent::McpServersChanged { servers } => {
                record_live_mcp(&self.cwd, &servers);
                if notify_mcp {
                    self.mcp_notice(mcp_lines(&servers));
                }
            }
            UiEvent::SubagentsChanged { subagents } => self.set_subagents(subagents),
            UiEvent::McpAuthorization {
                name,
                url,
                browser_opened,
            } => {
                self.notice(Notice::McpLogin {
                    name,
                    url: url.expose().to_string(),
                    opened: browser_opened,
                });
            }
            other => return Some(other),
        }
        None
    }

    fn mark_busy(&self) {
        self.entry(|e| e.idle_since = None);
    }

    fn set_jobs(&mut self, jobs: &[ShellJobInfo]) {
        self.jobs = jobs.iter().filter(|j| running_job(j)).count();
        {
            let mut pool = lock(&POOL);
            if let Some(e) = pool.get_mut(&self.id) {
                note_jobs(e, jobs);
            }
            recount_jobs(&pool);
        }
        crate::agent::wake();
    }

    /// Um comando, prewarm ou troca de modo, que não começam execução: atendidos já (com o motor
    /// parado, depois de passar para o modo que o comando pede). `Some`: o resto, que começa.
    fn answer(&mut self, msg: HostMsg) -> Option<HostMsg> {
        match msg {
            HostMsg::Command { command, mode, .. } => {
                let commands = &self.engine.channels.commands;
                if let Some(set) = mode.and_then(|m| self.modes.switch_for(m)) {
                    let _ = commands.send(set);
                }
                self.command(command);
                None
            }
            HostMsg::Mode(mode) => {
                self.modes.want = Some(mode);
                if let Some(set) = self.modes.sync() {
                    let _ = self.engine.channels.commands.send(set);
                }
                None
            }
            HostMsg::Prewarm => None,
            HostMsg::PrewarmSwitch(target) => {
                self.apply_prewarm_switch(*target);
                None
            }
            m => Some(m),
        }
    }

    /// Manda ao Slim um comando que ele atende em qualquer fase (com execução, no modo dela).
    fn command(&mut self, command: UiCommand) {
        if matches!(command, UiCommand::McpRefresh) {
            self.mcp_asked = true;
        }
        let _ = self.engine.channels.commands.send(command);
    }

    /// Aviso para a conversa deste motor fora de uma resposta (ver `take_notices`).
    fn notice(&self, n: Notice) {
        if let Some(s) = &self.session {
            push_notice(self.cwd.clone(), s.clone(), n);
            crate::agent::wake();
        }
    }

    /// A saída de um job pedida pela pessoa, com o comando dele.
    fn job_notice(&self, id: String, text: String) {
        let command = self
            .entry(|e| {
                e.job_list
                    .iter()
                    .chain(&e.job_done)
                    .find(|j| j.id == id)
                    .map(|j| j.command.clone())
            })
            .flatten()
            .unwrap_or_default();
        self.notice(Notice::JobOutput { id, command, text });
    }

    /// A lista dos servidores MCP vai para a conversa só quando a pessoa pediu (`/mcp`).
    fn mcp_notice(&mut self, text: String) {
        if std::mem::take(&mut self.mcp_asked) {
            self.notice(Notice::Text {
                text,
                is_error: false,
            });
        }
    }

    /// A conversa recebe o id da sessão em toda mensagem (a mesma sessão continua).
    fn greet(&self, sub: &Sub) {
        if let Some(s) = &self.session {
            sub.say(AgentEvent::SessionId(s.clone()));
        }
    }

    /// Manda a mensagem como o terminal manda (`PreparePrompt`, com o `@arquivo` anexado pelo
    /// Slim, as notas dos "!" e o fim dos jobs). Antes, modelo/esforço (se mudou ao vivo), modo e
    /// imagens: a mensagem só vai quando o Slim confirmar modo/imagens (ver `Gate`). `false`: caiu.
    fn send_prompt(&mut self, req: &RunRequest, st: &mut State, out: &mut Vec<AgentEvent>) -> bool {
        let parts = split_attachments(&self.cwd, &prompt_text(req));
        out.extend(parts.notes.into_iter().map(AgentEvent::Raw));
        self.next_prompt += 1;
        let admission = PromptAdmission {
            id: PromptId(self.next_prompt),
            generation: PromptGeneration(0),
            origin: PromptOrigin::Direct,
        };
        reset_for_prompt(st);
        st.admission = Some(admission);
        let prompt = UiCommand::PreparePrompt {
            prompt: parts.text,
            admission,
        };
        let mut gate = Gate {
            wait_prior: None,
            model: false,
            effort: false,
            mode: None,
            images: 0,
            pending_images: Vec::new(),
            refused: false,
            options: Vec::new(),
            prompt: None,
            since: Instant::now(),
        };
        let commands = &self.engine.channels.commands;
        let want_model = req.model.trim();
        let want_effort = AgentKind::Slim.effort_for(&req.effort);
        if self.in_flight_model.is_some() {
            gate.wait_prior = Some(ModelTarget {
                provider: req.provider.clone(),
                model: want_model.to_string(),
                effort: want_effort.to_string(),
            });
        } else if (self.key.provider != req.provider
            || self.key.model != want_model
            || self.key.effort != want_effort)
            && let Some(cmd) = live_model_command(&req.provider, want_model, want_effort)
        {
            let expect_effort = model_cmd_expects_effort(&cmd);
            if commands.send(cmd).is_err() {
                return false;
            }
            Self::record_model_switch(
                &mut self.in_flight_model,
                st,
                &mut gate,
                ModelTarget {
                    provider: req.provider.clone(),
                    model: want_model.to_string(),
                    effort: want_effort.to_string(),
                },
                expect_effort,
            );
        }
        if self.key.thinking != req.show_thinking {
            gate.options.push(UiCommand::SetThinkingDisplay {
                show: req.show_thinking,
            });
            st.pending_thinking = Some(req.show_thinking);
        }
        if self.key.anthropic_fast != req.anthropic_fast {
            gate.options.push(UiCommand::SetAnthropicFast {
                fast: req.anthropic_fast,
            });
            st.pending_fast = Some(req.anthropic_fast);
        }
        let want = mode_of(req);
        if let Some(set) = self.modes.switch_for(want) {
            if commands.send(set).is_err() {
                return false;
            }
            gate.mode = Some(want);
        }
        // Imagens que o Slim ainda tem de uma mensagem que não foi (as mesmas): não anexa de novo.
        let labels: Vec<String> = parts
            .images
            .iter()
            .map(|p| crate::store::folder_name(p))
            .collect();
        let skip = if labels.starts_with(&self.attached) {
            self.attached.len()
        } else {
            0
        };
        if skip == 0 && !self.attached.is_empty() {
            out.push(AgentEvent::Raw(format!("O Slim ainda tinha anexadas imagens de uma mensagem que não foi ({}): elas vão junto desta.", self.attached.join(", "))));
        }
        for p in &parts.images[skip..] {
            let path = p.to_string_lossy().into_owned();
            if gate.wait_prior.is_some() || gate.model || gate.effort {
                gate.pending_images.push(path);
            } else {
                if commands.send(UiCommand::AttachImage(path)).is_err() {
                    return false;
                }
                gate.images += 1;
            }
        }
        if gate.wait_prior.is_none()
            && !gate.model
            && !gate.effort
            && gate.mode.is_none()
            && gate.images == 0
            && gate.pending_images.is_empty()
        {
            for cmd in gate.options {
                if commands.send(cmd).is_err() {
                    return false;
                }
                st.live_busy_expected += 1;
            }
            return commands.send(prompt).is_ok();
        }
        gate.prompt = Some(prompt);
        st.gate = Some(gate);
        true
    }

    /// Começa o que chegou para o motor parado. `None`: fechar. `first`: o motor acabou de abrir
    /// para isto; se ele já caiu, a execução mostra o porquê (em vez de abrir outro motor).
    fn begin(&mut self, msg: HostMsg, first: bool) -> Option<Run> {
        match msg {
            HostMsg::Shutdown => None,
            // Atendidos antes de chegar aqui (ver `answer`); se chegarem, o motor segue parado.
            m @ (HostMsg::Command { .. }
            | HostMsg::Mode(_)
            | HostMsg::Prewarm
            | HostMsg::PrewarmSwitch(_)) => {
                let _ = self.answer(m);
                self.idle()
            }
            HostMsg::Prompt { req, sub } => {
                if self.session.is_none()
                    && self.pending_key.is_none()
                    && let Some(key) = req.local_session_key.clone()
                {
                    self.pending_key = Some(key);
                }
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                let mut run = Run::new(sub, self.state());
                let mut out = Vec::new();
                if !self.send_prompt(&req, &mut run.st, &mut out) && !first {
                    // O motor caiu: a mensagem abre outro quando este fechar.
                    let sub = run.sub.take()?;
                    self.pending.push_front(HostMsg::Prompt { req, sub });
                    return None;
                }
                if let Some(sub) = &run.sub {
                    self.greet(sub);
                    for ev in out {
                        sub.say(ev);
                    }
                }
                run.sent = Some(req);
                self.provider_ran = true;
                Some(run)
            }
            HostMsg::Compact {
                base,
                instructions,
                sub,
            } => {
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                if self
                    .engine
                    .channels
                    .commands
                    .send(UiCommand::Compact {
                        instructions: instructions.clone(),
                    })
                    .is_err()
                    && !first
                {
                    self.pending.push_front(HostMsg::Compact {
                        base,
                        instructions,
                        sub,
                    });
                    return None;
                }
                self.greet(&sub);
                let mut st = self.state();
                st.compact = true;
                self.provider_ran = true;
                Some(Run::new(sub, st))
            }
            HostMsg::Shell { base, command, sub } => {
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                let want = mode_of(&base);
                let commands = &self.engine.channels.commands;
                // O Slim só roda o "!" no automático e explica a recusa nos outros modos.
                let mut ok = self
                    .modes
                    .switch_for(want)
                    .is_none_or(|set| commands.send(set).is_ok());
                self.next_shell += 1;
                let request_id = self.next_shell;
                ok = ok
                    && commands
                        .send(UiCommand::RunUserShell {
                            request_id,
                            command: command.clone(),
                        })
                        .is_ok();
                if !ok && !first {
                    self.pending
                        .push_front(HostMsg::Shell { base, command, sub });
                    return None;
                }
                self.greet(&sub);
                let mut st = self.state();
                st.shell.pending = Some(request_id);
                Some(Run::new(sub, st))
            }
        }
    }

    /// Motor parado: espera a próxima mensagem, acompanha os jobs, passa adiante os avisos e
    /// adota a execução que ele começar sozinho (um job terminou). `None`: fechar.
    fn idle(&mut self) -> Option<Run> {
        let mut since = Instant::now();
        let mut marked_idle = false;
        // Um `SetMode` de antes da execução já foi confirmado nela ou recusado.
        self.modes.settled();
        loop {
            // Sempre drena `self.msgs` primeiro: detecta `Shutdown`/`Disconnected` antes de
            // disparar qualquer execução (ou marcar ocioso), responde comandos/modos e enfileira
            // mensagens de execução em `self.pending`.
            let mut answered_cmd = false;
            loop {
                match self.peek_msg.next(&self.msgs) {
                    Ok(HostMsg::Shutdown) | Err(TryRecvError::Disconnected) => return None,
                    Ok(m) => {
                        if matches!(m, HostMsg::Command { .. }) {
                            answered_cmd = true;
                        }
                        if let Some(m) = self.answer(m) {
                            self.pending.push_back(m);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if answered_cmd {
                since = Instant::now();
                marked_idle = false;
            }
            // Antes de começar uma mensagem pendente (ou dormir): o motor pode ter acabado de
            // começar uma execução sozinho ou ter caído.
            let (start, dead) = self.idle_events();
            if let Some((st, out)) = start {
                let mut run = self.adopt(st, out);
                if matches!(self.pending.front(), Some(HostMsg::Prompt { .. }))
                    && let Some(HostMsg::Prompt { req, sub }) = self.pending.pop_front()
                {
                    self.join(&mut run, req, sub);
                }
                return Some(run);
            }
            if dead {
                return None;
            }
            if let Some(m) = self.pending.pop_front() {
                return self.begin(m, false);
            }
            // Sem nada pendente: marca ocioso sob a trava de `POOL` apenas se `self.msgs`
            // continuar vazio (evita auto-evicção quando `open()` acabou de entregar uma mensagem).
            if !marked_idle {
                since = Instant::now();
                let record_provider = std::mem::take(&mut self.provider_ran);
                if !try_mark_idle_with_activity(self.id, since, record_provider, || {
                    self.peek_msg.probe(&self.msgs)
                }) {
                    self.provider_ran = record_provider;
                    continue;
                }
                marked_idle = true;
                // `try_mark_idle` pode ter evictado este próprio motor (enviando `Shutdown`).
                if self.peek_msg.probe(&self.msgs) {
                    continue;
                }
            }
            // A conversa quer outro modo (a troca chegou com o motor ocupado, ou o Slim recusou).
            if let Some(set) = self.modes.sync() {
                let _ = self.engine.channels.commands.send(set);
            }
            // Fecha por ociosidade ou login trocado, conferindo a caixa sob a trava: quem acabou
            // de mandar uma mensagem também mandou sob ela.
            let mut wait = IDLE_WAIT_MAX;
            let leave = {
                let mut pool = lock(&POOL);
                match pool.get_mut(&self.id) {
                    Some(e) if idle_expired(e, since) => match self.peek_msg.next(&self.msgs) {
                        Ok(m) => {
                            self.peek_msg = Peek::Item(m);
                            false
                        }
                        Err(_) => {
                            e.tx = None;
                            recount_jobs(&pool);
                            true
                        }
                    },
                    Some(e) => {
                        wait = idle_wait(e, since, Instant::now());
                        false
                    }
                    None => true,
                }
            };
            if leave {
                return None;
            }
            if self.peek_msg.probe(&self.msgs) {
                continue;
            }
            self.wait_channels(wait, true);
        }
    }

    /// Os eventos do motor parado. Devolve a execução que ele começou sozinho, se começou, e se
    /// ele caiu.
    pub(super) fn idle_events(&mut self) -> (Option<(State, Vec<AgentEvent>)>, bool) {
        let ch = &self.engine.channels;
        let mut events: Vec<UiEvent> = Vec::new();
        let mut drained = false;
        let mut dead = loop {
            match self.peek_ctrl.next(&ch.events) {
                Ok(
                    UiEvent::RunCancelled { run_id } | UiEvent::PromptRunCancelled { run_id, .. },
                ) => {
                    self.cancelled_runs.insert(run_id);
                    drained = true;
                }
                Ok(ev) => events.push(ev),
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        dead |= loop {
            match self.peek_data.next(&ch.events_data) {
                Ok(ev) => {
                    let started_id = match &ev {
                        UiEvent::RunStarted { run_id, .. }
                        | UiEvent::PromptRunStarted { run_id, .. } => Some(*run_id),
                        _ => None,
                    };
                    if let Some(run_id) = started_id {
                        if self.cancelled_runs.remove(&run_id) {
                            // `RunCancelled` na fila de controle ultrapassou este start na fila de dados.
                            drained = true;
                            continue;
                        }
                        events.push(ev);
                        // O resto já é da execução que começou.
                        break false;
                    }
                    events.push(ev);
                }
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        if !events.is_empty() || drained {
            ch.lane_space.notify_waiter();
        }
        let mut start = None;
        let mut forked = false;
        for ev in events {
            if self.handle_idle_in_flight_model(&ev) {
                continue;
            }
            match ev {
                // Outra sessão no lugar da desta conversa: o motor fecha (ver `SESSION_FORKED`).
                UiEvent::SessionSnapshot { session_id, .. } if self.forks(&session_id.0) => {
                    self.notice(Notice::Text {
                        text: SESSION_FORKED.into(),
                        is_error: true,
                    });
                    forked = true;
                }
                UiEvent::SessionSnapshot { session_id, .. }
                | UiEvent::SessionRestored { session_id, .. } => {
                    self.register(session_id.0.to_string())
                }
                // O app já diz isso ao mostrar a execução que o job acordou; a retomada, a conversa já mostra.
                UiEvent::Notification { message } if should_omit_idle_notification(&message) => {}
                // A troca de modo pedida com o motor parado chegou junto de uma execução que ele
                // começou sozinho: fica para quando ela acabar.
                UiEvent::Notification { message }
                    if message == BUSY_MODE && self.modes.sent.is_some() =>
                {
                    self.modes.settled()
                }
                UiEvent::Notification { message } => {
                    // A confiança no projeto mudou: o LSP só relê ao abrir, então o motor parado
                    // fecha (a próxima mensagem abre outro) e a epoch de trust sobe para que o
                    // hub reconstrua o manager com a nova decisão de confiança.
                    if is_trust_changed(&message) {
                        bump_trust_epoch(&self.cwd);
                    }
                    self.notice(Notice::Text {
                        text: message,
                        is_error: false,
                    });
                }
                UiEvent::RunFailed {
                    run_id: None,
                    message,
                } => self.notice(Notice::Text {
                    text: message,
                    is_error: true,
                }),
                UiEvent::JobOutput { id, output, .. } => self.job_notice(id, output.text),
                ev @ (UiEvent::RunStarted { .. } | UiEvent::PromptRunStarted { .. }) => {
                    start = Some(ev)
                }
                other => {
                    let _ = self.handle_session_ui_event(other, true);
                }
            }
        }
        if forked {
            return (None, true);
        }
        let start = start.map(|ev| {
            let (mut st, mut out) = (self.state(), Vec::new());
            project(ev, &mut st, &mut out);
            (st, out)
        });
        (start, dead)
    }

    /// O Slim informou uma sessão nova diferente da que este motor já tinha: a retomada não valeu
    /// e ele abriu outra (a conversa seguiria sem o histórico, numa sessão que ninguém enxerga).
    fn forks(&self, id: &str) -> bool {
        self.session.as_deref().is_some_and(|s| s != id)
    }

    /// Execução que o motor começou sozinho: vai para a conversa dela pelo `take_adopted`.
    fn adopt(&mut self, st: State, out: Vec<AgentEvent>) -> Run {
        self.mark_busy();
        self.provider_ran = true;
        let (handle, mut sub) = pair();
        sub.adopted = true;
        sub.attach_wake(&self.engine.channels.wake);
        match &self.session {
            Some(s) => {
                sub.say(AgentEvent::SessionId(s.clone()));
                for ev in out {
                    sub.say(ev);
                }
                lock(&ADOPTED).push((self.cwd.clone(), s.clone(), handle));
                crate::agent::wake();
            }
            None => drop(handle),
        }
        Run::new(sub, st)
    }

    /// A pessoa mandou uma mensagem enquanto o motor trabalhava sozinho: ela recebe o resto
    /// desta execução e a mensagem vai logo depois, sem um "Concluído" no meio.
    fn join(&self, run: &mut Run, req: RunRequest, sub: Sub) {
        sub.attach_wake(&self.engine.channels.wake);
        if let Some(old) = run.sub.replace(sub) {
            old.finish(Some(0));
        }
        if let Some(sub) = &run.sub {
            self.greet(sub);
            // Pedido que ninguém viu (a execução não estava sendo mostrada) volta a aparecer.
            for (id, a) in &run.st.asks {
                sub.say(AgentEvent::Ask {
                    id: id.clone(),
                    kind: a.kind,
                    text: a.text.clone(),
                    options: a.options.clone(),
                });
            }
        }
        run.after = Some(req);
        run.queued = true;
    }

    /// Para a execução (fechar o app, conversa apagada, quem pediu sumiu) antes de fechar o motor.
    fn abort(&self, run: &mut Run) {
        let _ = self.engine.channels.commands.send(UiCommand::CancelRun);
        if let Some(sub) = run.sub.take() {
            sub.finish(None);
        }
    }

    /// Fim de uma execução: as mensagens que o Slim não chegou a receber voltam para a fila do app.
    /// A que esperava esta execução também, a menos que a pessoa tenha parado a execução dela.
    fn finish(&mut self, run: &mut Run, end: End) {
        self.remember(&run.st);
        if let Some(sub) = run.sub.take() {
            requeue(run, &sub, end != End::Cancelled);
            sub.finish(if end == End::Cancelled { None } else { Some(0) });
        }
    }

    fn sync_entry_key(&self) {
        let updated = self.key.clone();
        self.entry(|e| e.key = updated);
    }

    fn apply_prewarm_switch(&mut self, target: EngineKey) {
        let commands = &self.engine.channels.commands;
        if self.in_flight_model.is_none()
            && (self.key.provider != target.provider
                || self.key.model != target.model
                || self.key.effort != target.effort)
            && let Some(cmd) = live_model_command(&target.provider, &target.model, &target.effort)
        {
            let expect_effort = model_cmd_expects_effort(&cmd);
            if commands.send(cmd).is_ok() {
                self.in_flight_model = Some(PendingModel {
                    provider: target.provider,
                    model: target.model,
                    effort: target.effort,
                    need_model: true,
                    need_effort: expect_effort,
                    confirmed: false,
                });
            }
        }
        let mut opts_changed = false;
        if self.key.thinking != target.thinking
            && commands
                .send(UiCommand::SetThinkingDisplay {
                    show: target.thinking,
                })
                .is_ok()
        {
            self.key.thinking = target.thinking;
            opts_changed = true;
        }
        if self.key.anthropic_fast != target.anthropic_fast
            && commands
                .send(UiCommand::SetAnthropicFast {
                    fast: target.anthropic_fast,
                })
                .is_ok()
        {
            self.key.anthropic_fast = target.anthropic_fast;
            opts_changed = true;
        }
        if opts_changed {
            self.sync_entry_key();
        }
    }

    fn record_model_switch(
        in_flight_model: &mut Option<PendingModel>,
        st: &mut State,
        gate: &mut Gate,
        target: ModelTarget,
        expect_effort: bool,
    ) {
        let pm = PendingModel {
            provider: target.provider,
            model: target.model,
            effort: target.effort,
            need_model: true,
            need_effort: expect_effort,
            confirmed: false,
        };
        *in_flight_model = Some(pm.clone());
        st.pending_model = Some(pm);
        st.live_busy_expected += 1;
        gate.model = true;
        gate.effort = expect_effort;
        gate.since = Instant::now();
    }

    fn commit_in_flight_model(&mut self) {
        if let Some(pm) = self.in_flight_model.take() {
            self.key.provider = pm.provider;
            self.key.model = pm.model;
            self.key.effort = pm.effort;
            self.sync_entry_key();
        }
    }

    fn track_in_flight_model(&mut self, ev: &UiEvent) -> InFlightOutcome {
        let confirm_flag = |this: &mut Self, is_model: bool| {
            let Some(pm) = this.in_flight_model.as_mut() else {
                return InFlightOutcome::None;
            };
            let need = if is_model {
                &mut pm.need_model
            } else {
                &mut pm.need_effort
            };
            if *need {
                *need = false;
                if !pm.need_model && !pm.need_effort {
                    pm.confirmed = true;
                }
            }
            if pm.confirmed {
                this.commit_in_flight_model();
                InFlightOutcome::Confirmed
            } else {
                InFlightOutcome::Progressed
            }
        };
        match ev {
            UiEvent::AuthStateChanged { .. } => InFlightOutcome::Progressed,
            UiEvent::ModelChanged { .. } => confirm_flag(self, true),
            UiEvent::EffortChanged { .. } => confirm_flag(self, false),
            UiEvent::Notification { message } if message == BUSY => {
                if self
                    .in_flight_model
                    .as_ref()
                    .is_some_and(|pm| pm.need_model)
                {
                    self.in_flight_model = None;
                    InFlightOutcome::Busy
                } else {
                    InFlightOutcome::None
                }
            }
            UiEvent::Notification { message } if model_switch_refused(message) => self
                .in_flight_model
                .take()
                .map_or(InFlightOutcome::None, InFlightOutcome::Refused),
            _ => InFlightOutcome::None,
        }
    }

    fn handle_idle_in_flight_model(&mut self, ev: &UiEvent) -> bool {
        !matches!(self.track_in_flight_model(ev), InFlightOutcome::None)
    }

    pub(super) fn advance_wait_prior(
        &mut self,
        st: &mut State,
        out: &mut Vec<AgentEvent>,
        can_chain: bool,
    ) {
        if !can_chain || st.gate.as_ref().is_some_and(|g| g.refused) || st.end.is_some() {
            return;
        }
        let Some(target) = st.gate.as_mut().and_then(|g| g.wait_prior.take()) else {
            return;
        };
        if self.key.provider == target.provider
            && self.key.model == target.model
            && self.key.effort == target.effort
        {
            open_gate(st);
            return;
        }
        let can_live = self.key.provider == target.provider
            || cross_provider_live_switch_supported(&target.provider);
        let Some(cmd) = can_live
            .then(|| live_model_command(&target.provider, &target.model, &target.effort))
            .flatten()
        else {
            abort_gate(
                st,
                out,
                false,
                "O modelo anterior ainda estava trocando; mande de novo para reabrir o Slim no modelo pedido."
                    .into(),
            );
            return;
        };
        let expect_effort = model_cmd_expects_effort(&cmd);
        st.cmds.push(cmd);
        if let Some(mut g) = st.gate.take() {
            Self::record_model_switch(&mut self.in_flight_model, st, &mut g, target, expect_effort);
            st.gate = Some(g);
        }
    }

    fn handle_run_ui_event(
        &mut self,
        ev: UiEvent,
        st: &mut State,
        out: &mut Vec<AgentEvent>,
        can_chain: bool,
    ) {
        let outcome = self.track_in_flight_model(&ev);
        let waiting_prior = st.gate.as_ref().is_some_and(|g| g.wait_prior.is_some());
        let gate_waiting_model = st.gate.as_ref().is_some_and(|g| g.model || g.effort);
        let gate_refused = st.gate.as_ref().is_some_and(|g| g.refused);
        match outcome {
            InFlightOutcome::None => project(ev, st, out),
            InFlightOutcome::Progressed => {
                if !waiting_prior && gate_waiting_model {
                    project(ev, st, out);
                }
            }
            InFlightOutcome::Confirmed => {
                if waiting_prior {
                    self.advance_wait_prior(st, out, can_chain);
                } else if gate_waiting_model {
                    project(ev, st, out);
                }
            }
            InFlightOutcome::Busy => {
                if waiting_prior {
                    if let Some(g) = st.gate.as_mut() {
                        g.wait_prior = None;
                        g.refused = true;
                    }
                    if st.end != Some(End::Failed) || (!st.ours && st.admission.is_some()) {
                        st.busy = true;
                    }
                    open_gate(st);
                } else if gate_waiting_model {
                    project(ev, st, out);
                }
            }
            InFlightOutcome::Refused(refused_pm) => {
                if waiting_prior {
                    let same_target = st
                        .gate
                        .as_ref()
                        .and_then(|g| g.wait_prior.as_ref())
                        .is_some_and(|t| refused_pm.matches_target(t));
                    let autonomous_ended = !st.dead
                        && !st.ours
                        && st.ended_run_id.is_some()
                        && st.ended_admission.is_none()
                        && st.admission.is_some()
                        && matches!(st.end, Some(End::Completed | End::Failed));
                    if gate_refused
                        || (st.end.is_some() && !autonomous_ended)
                        || (!can_chain && !autonomous_ended)
                    {
                        if let Some(g) = st.gate.as_mut() {
                            g.wait_prior = None;
                        }
                    } else if same_target {
                        let msg = match ev {
                            UiEvent::Notification { message } => message,
                            _ => String::new(),
                        };
                        if missing_login_notice(&msg) {
                            st.no_provider = true;
                        }
                        abort_gate(st, out, false, msg);
                    } else if can_chain {
                        self.advance_wait_prior(st, out, can_chain);
                    }
                } else if gate_waiting_model && !gate_refused {
                    project(ev, st, out);
                }
            }
        }
    }

    fn poll_data(&mut self, drained: &mut bool, dead: &mut bool) -> Option<UiEvent> {
        match self.peek_data.next(&self.engine.channels.events_data) {
            Ok(ev) => {
                *drained = true;
                Some(ev)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *dead = true;
                None
            }
        }
    }

    fn drain_ctrl_lane(
        &mut self,
        st: &mut State,
        out: &mut Vec<AgentEvent>,
        held_cancels: &mut Vec<UiEvent>,
        drained: &mut bool,
        can_chain: bool,
    ) -> bool {
        loop {
            match self.peek_ctrl.next(&self.engine.channels.events) {
                Ok(ev) => {
                    *drained = true;
                    if let Some((run_id, admission)) = cancel_info(&ev) {
                        if st.end.is_some() {
                            if !cancel_matches_ended(st, run_id, admission) {
                                self.cancelled_runs.insert(run_id);
                            }
                        } else if let Some(cur) = active_run_id(st) {
                            if cur == run_id {
                                project(ev, st, out);
                            } else {
                                self.cancelled_runs.insert(run_id);
                            }
                        } else if admission
                            .is_some_and(|adm| st.admission.is_some_and(|a| a != adm))
                        {
                            self.cancelled_runs.insert(run_id);
                        } else {
                            held_cancels.push(ev);
                        }
                    } else {
                        self.handle_run_ui_event(ev, st, out, can_chain);
                    }
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return true,
            }
        }
    }

    fn drive(&mut self, run: &mut Run) -> Next {
        let mut out = Vec::new();
        let mut step_wake = StepWakeCoalescer::default();
        loop {
            loop {
                match self.peek_msg.next(&self.msgs) {
                    Ok(HostMsg::Prompt { req, sub })
                        if run.after.is_none()
                            && !run.detached
                            && run.sub.as_ref().is_none_or(|s| s.adopted)
                            && run.cancel_at.is_none()
                            && !run.cancel_sent
                            && !run.early_cancel
                            && run.close_at.is_none() =>
                    {
                        self.join(run, req, sub)
                    }
                    Ok(
                        msg @ (HostMsg::Prompt { .. }
                        | HostMsg::Compact { .. }
                        | HostMsg::Shell { .. }),
                    ) => self.pending.push_back(msg),
                    // Com execução, o comando vai no modo dela (o Slim recusa trocar no meio, como no
                    // terminal); a troca de modo fica para quando o motor parar.
                    Ok(HostMsg::Command { command, .. }) => self.command(command),
                    Ok(HostMsg::Mode(mode)) => self.modes.want = Some(mode),
                    Ok(HostMsg::Prewarm | HostMsg::PrewarmSwitch(_)) => {}
                    Ok(HostMsg::Shutdown) | Err(TryRecvError::Disconnected) => {
                        self.abort(run);
                        return Next::Close;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            // Some(true): fechar o motor; Some(false): só parar de encaminhar.
            let mut stop = None;
            if let Some(sub) = run.sub.as_mut() {
                loop {
                    match sub.peek_ctl.next(&sub.ctl) {
                        Ok(Ctl::Cancel) => {
                            run.cancel_at.get_or_insert_with(Instant::now);
                        }
                        Ok(Ctl::Reply(id, r)) => {
                            let command = answer(&mut run.st, &id, r);
                            run.st.cmds.extend(command);
                        }
                        Ok(Ctl::Steer(text)) => steer(&mut run.st, text),
                        Ok(Ctl::Retry) => run.st.cmds.push(UiCommand::RetryProvider),
                        // Fechar o app ou apagar a sessão: encerra já.
                        Ok(Ctl::Shutdown) => {
                            stop = Some(true);
                            break;
                        }
                        // O dono largou a execução. A que o motor começou sozinho segue sem ser mostrada.
                        Err(TryRecvError::Disconnected) => {
                            stop = Some(!sub.adopted);
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
            }
            match stop {
                Some(true) => {
                    self.abort(run);
                    return Next::Close;
                }
                Some(false) => run.sub = None,
                None => {}
            }
            let mut drained = false;
            let mut held_cancels = Vec::new();
            let can_chain = run.cancel_at.is_none() && run.st.end.is_none();
            let mut dead = self.drain_ctrl_lane(
                &mut run.st,
                &mut out,
                &mut held_cancels,
                &mut drained,
                can_chain,
            );
            if run.st.end.is_none() && run.st.tools.deferred.is_none() && !held_cancels.is_empty() {
                let mut pre_start = Vec::new();
                let mut first_start = None;
                while let Some(ev) = self.poll_data(&mut drained, &mut dead) {
                    if let Some((run_id, _)) = start_info(&ev) {
                        if self.cancelled_runs.remove(&run_id) {
                            run.st.skip_cancelled_run = true;
                            continue;
                        }
                        first_start = Some(ev);
                        break;
                    }
                    pre_start.push(ev);
                }
                let mut start_matched = false;
                if let Some(start_ev) = first_start.as_ref() {
                    let (first_id, first_adm) = start_info(start_ev).expect("start event");
                    for cancel_ev in held_cancels.drain(..) {
                        let (cid, cadm) = cancel_info(&cancel_ev).expect("cancel event");
                        let same_adm = cadm.zip(first_adm).is_none_or(|(ca, fa)| ca == fa);
                        if cid == first_id && same_adm && !start_matched {
                            start_matched = true;
                            project(cancel_ev, &mut run.st, &mut out);
                        } else {
                            self.cancelled_runs.insert(cid);
                        }
                    }
                } else {
                    let mut applied = false;
                    for cancel_ev in held_cancels.drain(..) {
                        let (cid, _) = cancel_info(&cancel_ev).expect("cancel event");
                        if !applied {
                            applied = true;
                            project(cancel_ev, &mut run.st, &mut out);
                        } else {
                            self.cancelled_runs.insert(cid);
                        }
                    }
                }
                for ev in pre_start {
                    if !run.st.skip_cancelled_run || !is_run_scoped_event(&ev) {
                        let chain = can_chain && run.st.end.is_none();
                        self.handle_run_ui_event(ev, &mut run.st, &mut out, chain);
                    }
                }
                run.st.skip_cancelled_run = false;
                if let Some(start_ev) = first_start
                    && !start_matched
                {
                    project(start_ev, &mut run.st, &mut out);
                }
            }
            for cancel_ev in held_cancels {
                if let Some((run_id, admission)) = cancel_info(&cancel_ev)
                    && (run.st.end.is_none() || !cancel_matches_ended(&run.st, run_id, admission))
                {
                    self.cancelled_runs.insert(run_id);
                }
            }
            while run.st.end.is_none()
                && run.st.tools.deferred.is_none()
                && let Some(ev) = self.poll_data(&mut drained, &mut dead)
            {
                if let Some((run_id, _)) = start_info(&ev) {
                    if self.cancelled_runs.remove(&run_id) {
                        run.st.skip_cancelled_run = true;
                        continue;
                    }
                    run.st.skip_cancelled_run = false;
                    project(ev, &mut run.st, &mut out);
                } else if !run.st.skip_cancelled_run || !is_run_scoped_event(&ev) {
                    let chain = can_chain && run.st.end.is_none();
                    self.handle_run_ui_event(ev, &mut run.st, &mut out, chain);
                }
            }
            // Se o motor caiu ou a saída completa das ferramentas não chegou a tempo, libera as
            // prévias e projeta o fim adiado antes de checar falha sintética ou drenar a cauda.
            if dead
                || run
                    .st
                    .tools
                    .deferred
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() > PAGE_WAIT)
            {
                flush_pages(&mut run.st, &mut out);
            }
            if dead && run.st.end.is_none() {
                fail(
                    &mut run.st,
                    &mut out,
                    "O Slim encerrou sem concluir a resposta.".into(),
                );
            }
            if run.st.end.is_some() {
                // Drena eventos de controle e de dados já enfileirados desta execução (como
                // `QueuedUserAdded`, `JobsChanged`, `SubagentsChanged`) sem invadir a próxima.
                let mut ignored_cancels = Vec::new();
                dead |= self.drain_ctrl_lane(
                    &mut run.st,
                    &mut out,
                    &mut ignored_cancels,
                    &mut drained,
                    false,
                );
                while let Some(ev) = self.poll_data(&mut drained, &mut dead) {
                    match ev {
                        UiEvent::RunStarted { run_id, .. }
                            if run.st.ended_run_id == Some(run_id) =>
                        {
                            // `RunCancelled` na fila de controle ultrapassou o `RunStarted`
                            // desta mesma execução na fila de dados; descarta em vez de guardar.
                        }
                        UiEvent::PromptRunStarted {
                            admission, run_id, ..
                        } if run.st.ended_run_id == Some(run_id)
                            || run.st.ended_admission == Some(admission) => {}
                        ev @ (UiEvent::RunStarted { .. } | UiEvent::PromptRunStarted { .. }) => {
                            self.peek_data = Peek::Item(ev);
                            break;
                        }
                        ev => {
                            if !run.st.skip_cancelled_run || !is_run_scoped_event(&ev) {
                                self.handle_run_ui_event(ev, &mut run.st, &mut out, false);
                            }
                        }
                    }
                }
                flush_held_tools(&mut run.st, &mut out);
            }
            // Libera quem estava esperando espaço nas filas do Slim.
            if drained {
                self.engine.channels.lane_space.notify_waiter();
            }
            for command in take_commands(&mut run.st) {
                let _ = self.engine.channels.commands.send(command);
            }
            if run.st.end.is_none() && run.st.refused.is_some_and(|t| t.elapsed() > REFUSAL_WAIT) {
                run.st.admission = None;
                fail(
                    &mut run.st,
                    &mut out,
                    "O Slim não aceitou a mensagem.".into(),
                );
            }
            if let Some(g) = run.st.gate.take_if(|g| g.since.elapsed() > GATE_WAIT)
                && !g.refused
                && run.st.end.is_none()
            {
                let msg = if g.wait_prior.is_some() || g.model || g.effort {
                    "O Slim não confirmou a troca de modelo ou o preparo da mensagem a tempo."
                } else {
                    "O Slim não confirmou o modo e as imagens da mensagem a tempo."
                };
                abort_gate(&mut run.st, &mut out, true, msg.into());
            }
            if let Some(s) = run.st.session.take() {
                if self.forks(&s) {
                    // A conversa não troca de sessão calada: a mensagem para (sem resposta sem o
                    // histórico) e o motor fecha; a próxima abre a sessão dela de novo.
                    out.retain(|e| !matches!(e, AgentEvent::SessionId(id) if *id == s));
                    let stop = match run.st.admission.filter(|_| !run.st.running) {
                        Some(admission) => UiCommand::CancelPromptPreparation { admission },
                        None => UiCommand::CancelRun,
                    };
                    let _ = self.engine.channels.commands.send(stop);
                    if run.st.end.is_none() {
                        flush_pages(&mut run.st, &mut out);
                        fail(&mut run.st, &mut out, SESSION_FORKED.into());
                    }
                    run.st.dead = true;
                } else {
                    self.register(s);
                }
            }
            if std::mem::take(&mut run.st.no_provider) {
                self.entry(|e| e.no_login = true);
            }
            if let Some(jobs) = run.st.jobs.take() {
                self.set_jobs(&jobs);
            }
            if let Some(mode) = run.st.mode.take() {
                self.modes.confirmed(mode);
            }
            if let Some(notes) = run.st.shell.notes.take() {
                self.entry(|e| e.shell_notes = notes);
            }
            if let Some(labels) = run.st.attached.take() {
                self.attached = labels;
            }
            let mut key_changed = false;
            if run.st.pending_model.as_ref().is_some_and(|pm| pm.confirmed)
                && let Some(pm) = run.st.pending_model.take()
            {
                self.key.provider = pm.provider;
                self.key.model = pm.model;
                self.key.effort = pm.effort;
                key_changed = true;
            }
            if std::mem::take(&mut run.st.commit_options) && !run.st.busy {
                if let Some(thinking) = run.st.pending_thinking.take() {
                    self.key.thinking = thinking;
                    key_changed = true;
                }
                if let Some(fast) = run.st.pending_fast.take() {
                    self.key.anthropic_fast = fast;
                    key_changed = true;
                }
            }
            if key_changed {
                self.sync_entry_key();
            }
            for n in std::mem::take(&mut run.st.notices) {
                match n {
                    Notice::JobOutput { id, text, .. } => self.job_notice(id, text),
                    n => self.notice(n),
                }
            }
            if let Some(views) = run.st.mcp_views.take() {
                record_live_mcp(&self.cwd, &views);
            }
            if let Some(subagents) = run.st.subagents.take() {
                self.set_subagents(subagents);
            }
            if !run.st.usage.context_updates.is_empty() {
                self.sync_pending_key();
                let key = self.session.as_deref().or(self.pending_key.as_deref());
                update_live_context(
                    &self.cwd,
                    key,
                    std::mem::take(&mut run.st.usage.context_updates),
                );
            }
            if let Some(text) = run.st.mcp.take() {
                self.mcp_notice(text);
            }
            if std::mem::take(&mut run.st.trust_changed) {
                bump_trust_epoch(&self.cwd);
            }
            // O Slim estava numa execução que começou sozinho: a mensagem vai quando ela acabar.
            if std::mem::take(&mut run.st.busy) && run.after.is_none() {
                run.after = run.sent.take();
            }
            dead |= run.st.dead;
            let ended = run.st.end;
            let autonomous_ended = ended.is_some()
                && !dead
                && ended != Some(End::Cancelled)
                && !run.detached
                && run.sub.is_some()
                && run.cancel_at.is_none()
                && !run.st.ours
                && run.st.ended_run_id.is_some()
                && run.st.ended_admission.is_none()
                && run.st.admission.is_some()
                && run.after.is_none();
            if autonomous_ended && run.st.gate.as_ref().is_some_and(|g| g.refused) {
                run.after = run.sent.take();
            }
            let awaiting_in_flight_prompt = autonomous_ended
                && run.st.gate.as_ref().is_none_or(|g| !g.refused)
                && run.after.is_none();
            if (ended.is_some() && (run.after.is_some() || awaiting_in_flight_prompt))
                || run.st.refused.is_some()
                || run.st.end == Some(End::Failed)
            {
                out.retain(|e| !matches!(e, AgentEvent::Done { .. }));
            }
            coalesce_deltas(&mut out);
            // Só sinal de vida não muda nada na tela: o vigia de agente parado lê na volta de
            // 1 s do app (`App::next_poll`), sem um quadro inteiro redesenhado por batida.
            // Rajadas de passos internos de uma célula CodeMode são coalescidas em uma janela curta.
            let should_wake = step_wake.observe_and_should_wake(&out, Instant::now());
            let mut lost = false;
            if let Some(sub) = &run.sub {
                for ev in out.drain(..) {
                    if !sub.say(ev) {
                        lost = true;
                        break;
                    }
                }
            }
            out.clear();
            if lost {
                if run.sub.as_ref().is_some_and(|s| s.adopted) {
                    run.sub = None;
                } else {
                    self.abort(run);
                    return Next::Close;
                }
            }
            if should_wake {
                crate::agent::wake();
            }
            if let Some(end) = ended {
                step_wake.reset_cells();
                if awaiting_in_flight_prompt {
                    if let Some(sub) = &run.sub {
                        for text in std::mem::take(&mut run.st.steers)
                            .into_iter()
                            .chain(std::mem::take(&mut run.st.steer_backlog))
                        {
                            sub.say(AgentEvent::Requeue { text, shown: false });
                        }
                    }
                    self.remember(&run.st);
                    let admission = run.st.admission;
                    let pending_thinking = run.st.pending_thinking;
                    let pending_fast = run.st.pending_fast;
                    let options_refused = run.st.options_refused;
                    let pending_model = run.st.pending_model.take();
                    let live_busy_expected = run.st.live_busy_expected;
                    let gate = run.st.gate.take();
                    run.st = self.state();
                    run.st.admission = admission;
                    run.st.pending_thinking = pending_thinking;
                    run.st.pending_fast = pending_fast;
                    run.st.options_refused = options_refused;
                    run.st.pending_model = pending_model;
                    run.st.live_busy_expected = live_busy_expected;
                    run.st.gate = gate;
                    if self.in_flight_model.is_none()
                        && run.st.gate.as_ref().is_some_and(|g| g.wait_prior.is_some())
                    {
                        self.advance_wait_prior(&mut run.st, &mut out, true);
                    }
                    continue;
                }
                if !dead
                    && end != End::Cancelled
                    && !run.detached
                    && run.sub.is_some()
                    && run.cancel_at.is_none()
                    && let Some(req) = run.after.take()
                {
                    // Acabou a execução que o motor começou sozinho: agora a mensagem da pessoa.
                    run.queued = false;
                    run.cancel_at = None;
                    run.close_at = None;
                    run.cancel_sent = false;
                    run.early_cancel = false;
                    if self.send_prompt(&req, &mut run.st, &mut out) {
                        run.sent = Some(req);
                        self.provider_ran = true;
                        continue;
                    }
                    // O motor caiu antes de receber a mensagem: ela volta para a fila do app e
                    // abre outro motor.
                    out.clear();
                    run.after = Some(req);
                    self.finish(run, End::Failed);
                    return Next::Close;
                }
                let final_end = if run.cancel_at.is_some() {
                    End::Cancelled
                } else {
                    end
                };
                self.finish(run, final_end);
                // A mensagem falhou antes de o Slim criar a sessão: ninguém acha este motor (a
                // próxima mensagem abre outro), então ele não fica parado à toa com MCP e LSP.
                let orphan = self.session.is_none() && self.jobs == 0 && self.subagents == 0;
                return if dead || orphan {
                    Next::Close
                } else {
                    Next::Idle
                };
            }
            if let Some(at) = run.cancel_at {
                let st = &mut run.st;
                if st.tools.deferred.is_some() {
                    // A execução já terminou no Slim e só aguarda páginas de ferramenta:
                    // conclui localmente sem mandar `CancelRun` a uma execução autônoma seguinte.
                    flush_pages(st, &mut out);
                    continue;
                }
                if !st.running && st.shell.pending.is_none() && !st.compact {
                    if st.gate.take().is_some() {
                        // A mensagem nem foi ao Slim (esperava o modo e as imagens): para aqui.
                        st.pending_thinking = None;
                        st.pending_fast = None;
                        flush_pages(st, &mut out);
                        st.end = Some(End::Cancelled);
                    } else if let Some(admission) = st.admission
                        && !run.early_cancel
                    {
                        // O Slim larga a preparação da mensagem (a renovação do login, por exemplo)
                        // ou, se ela já começou, a própria execução (e ignora o `CancelRun` que
                        // vier depois, que sem isso forçaria o fim).
                        run.early_cancel = self
                            .engine
                            .channels
                            .commands
                            .send(UiCommand::CancelPromptPreparation { admission })
                            .is_ok();
                    }
                } else if !run.cancel_sent {
                    run.cancel_sent = self
                        .engine
                        .channels
                        .commands
                        .send(UiCommand::CancelRun)
                        .is_ok();
                }
                // O Slim não fechou o turno a tempo: quem pediu não espera mais.
                if at.elapsed() > STOP_GRACE {
                    if let Some(sub) = run.sub.take() {
                        requeue(run, &sub, false);
                        sub.finish(None);
                    }
                    // A mensagem cancelada nunca deve disparar em segundo plano após `STOP_GRACE`.
                    run.after = None;
                    run.detached = true;
                    // Com jobs rodando, o motor fica por eles (no terminal a parada também não
                    // fecha o motor, os jobs nem o MCP): a execução segue sem ser mostrada até o
                    // Slim confirmar o fim, e uma mensagem nova espera por ela. Sem job, o motor
                    // ganha mais um prazo: o Slim força o fim sozinho, e fechar já faria a
                    // próxima mensagem pagar a retomada fria.
                    run.cancel_at = None;
                    if self.jobs == 0 && self.subagents == 0 {
                        run.close_at.get_or_insert(Instant::now() + STOP_GRACE * 2);
                    }
                    continue;
                }
            }
            if run.detached && self.jobs == 0 && self.subagents == 0 {
                run.close_at.get_or_insert(Instant::now() + STOP_GRACE * 2);
            }
            if run.close_at.is_some_and(|at| Instant::now() >= at) {
                // Nem o fim forçado veio: a mensagem que esperava volta para a fila do app.
                self.finish(run, End::Failed);
                return Next::Close;
            }
            if run.st.end.is_some() || !run.st.cmds.is_empty() {
                continue;
            }
            let now = Instant::now();
            let deadline = [
                run.st
                    .refused
                    .map(|t| (t + REFUSAL_WAIT).saturating_duration_since(now)),
                run.st
                    .gate
                    .as_ref()
                    .filter(|g| !g.refused)
                    .map(|g| (g.since + GATE_WAIT).saturating_duration_since(now)),
                run.st
                    .tools
                    .deferred
                    .as_ref()
                    .map(|(_, at)| (*at + PAGE_WAIT).saturating_duration_since(now)),
                run.cancel_at
                    .map(|at| (at + STOP_GRACE).saturating_duration_since(now)),
                run.close_at.map(|at| at.saturating_duration_since(now)),
                step_wake.next_deadline(now),
            ]
            .into_iter()
            .flatten()
            .min();
            let wait_for = match deadline {
                Some(d) => d.min(DRIVE_DEADLINE_CAP),
                None => DRIVE_WAIT_MAX,
            };
            if !wait_for.is_zero() {
                let _ = self.engine.channels.wake.wait_armed_timeout(wait_for, || {
                    let ctl_ready = run.sub.as_mut().is_some_and(|s| s.peek_ctl.probe(&s.ctl));
                    self.peek_msg.probe(&self.msgs)
                        || ctl_ready
                        || self.peek_ctrl.probe(&self.engine.channels.events)
                        || (run.st.tools.deferred.is_none()
                            && self.peek_data.probe(&self.engine.channels.events_data))
                });
            }
        }
    }
}

#[cfg(test)]
pub(super) struct FakeHostRig {
    pub(super) host: Host,
    pub(super) msgs_tx: Sender<HostMsg>,
    pub(super) ctrl_tx: Sender<UiEvent>,
    pub(super) data_tx: Sender<UiEvent>,
    pub(super) cmds_rx: Receiver<UiCommand>,
    pub(super) wake: WakeSignal,
}

#[cfg(test)]
impl Host {
    pub(super) fn fake_for_test(id: u64, cwd: PathBuf, session: Option<String>) -> FakeHostRig {
        let (msgs_tx, msgs) = channel();
        let (ctrl_tx, events) = channel();
        let (data_tx, events_data) = channel();
        let (commands, cmds_rx) = channel();
        let wake = WakeSignal::new().unwrap();
        let lane_space = WakeSignal::new().unwrap();
        let done = DoneSignal::new();
        let engine = Engine {
            channels: UiChannels {
                commands,
                wake: wake.clone(),
                lane_space,
                events,
                events_data,
            },
            _runtime: None,
        };
        let host = Host {
            id,
            engine,
            msgs,
            done,
            cwd,
            session,
            pending_key: None,
            key: EngineKey::default(),
            modes: Modes::new(OperatingMode::Auto),
            attached: Vec::new(),
            next_prompt: 1,
            next_shell: 1,
            pending: VecDeque::new(),
            peek_msg: Peek::Empty,
            peek_ctrl: Peek::Empty,
            peek_data: Peek::Empty,
            cancelled_runs: HashSet::new(),
            jobs: 0,
            subagents: 0,
            memory: Memory::default(),
            mcp_asked: false,
            in_flight_model: None,
            provider_ran: false,
        };
        FakeHostRig {
            host,
            msgs_tx,
            ctrl_tx,
            data_tx,
            cmds_rx,
            wake,
        }
    }

    pub(super) fn begin_for_test(&mut self, msg: HostMsg) -> Option<Run> {
        self.begin(msg, true)
    }

    pub(super) fn drive_for_test(&mut self, run: &mut Run) -> Next {
        self.drive(run)
    }

    pub(super) fn peek_data_for_test(&mut self) -> Option<UiEvent> {
        self.peek_data.next(&self.engine.channels.events_data).ok()
    }

    pub(super) fn pending_len_for_test(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn key_for_test(&self) -> &EngineKey {
        &self.key
    }

    pub(super) fn set_key_for_test(&mut self, key: EngineKey) {
        self.key = key.clone();
        self.entry(|e| e.key = key);
    }

    pub(super) fn expire_gate_for_test(&self, run: &mut Run) {
        if let Some(g) = run.st.gate.as_mut() {
            g.since = Instant::now() - GATE_WAIT - Duration::from_secs(1);
        }
    }

    pub(super) fn adopt_for_test(&mut self, st: State, out: Vec<AgentEvent>) -> Run {
        self.adopt(st, out)
    }

    pub(super) fn idle_events_for_test(&mut self) -> (Option<(State, Vec<AgentEvent>)>, bool) {
        self.idle_events()
    }
}

fn model_cmd_expects_effort(cmd: &UiCommand) -> bool {
    !matches!(
        cmd,
        UiCommand::SetAntigravityModel { effort: None, .. }
            | UiCommand::SetQoderModel { effort: None, .. }
            | UiCommand::SetDevinModel { effort: None, .. }
    )
}

fn cancel_info(ev: &UiEvent) -> Option<(u64, Option<PromptAdmission>)> {
    match ev {
        UiEvent::RunCancelled { run_id } => Some((*run_id, None)),
        UiEvent::PromptRunCancelled { admission, run_id } => Some((*run_id, Some(*admission))),
        _ => None,
    }
}

fn start_info(ev: &UiEvent) -> Option<(u64, Option<PromptAdmission>)> {
    match ev {
        UiEvent::RunStarted { run_id, .. } => Some((*run_id, None)),
        UiEvent::PromptRunStarted {
            admission, run_id, ..
        } => Some((*run_id, Some(*admission))),
        _ => None,
    }
}

fn active_run_id(st: &State) -> Option<u64> {
    st.run_id.or_else(|| {
        st.tools.deferred.as_ref().and_then(|(ev, _)| match ev {
            UiEvent::RunCompleted { run_id }
            | UiEvent::PromptRunCompleted { run_id, .. }
            | UiEvent::RunStopped { run_id, .. }
            | UiEvent::PromptRunStopped { run_id, .. }
            | UiEvent::RunFailed {
                run_id: Some(run_id),
                ..
            }
            | UiEvent::PromptRunFailed {
                run_id: Some(run_id),
                ..
            } => Some(*run_id),
            _ => None,
        })
    })
}

fn cancel_matches_ended(st: &State, run_id: u64, admission: Option<PromptAdmission>) -> bool {
    st.ended_run_id == Some(run_id) || admission.is_some_and(|a| st.ended_admission == Some(a))
}

fn is_run_scoped_event(ev: &UiEvent) -> bool {
    matches!(
        ev,
        UiEvent::AssistantDelta { .. }
            | UiEvent::AssistantEnded
            | UiEvent::ThinkingStarted
            | UiEvent::ThinkingDelta { .. }
            | UiEvent::ThinkingEnded
            | UiEvent::ThinkingClassificationChanged { .. }
            | UiEvent::ToolStarted { .. }
            | UiEvent::ToolPrepared { .. }
            | UiEvent::ToolAdmitted { .. }
            | UiEvent::ToolOutput { .. }
            | UiEvent::ToolProgress { .. }
            | UiEvent::ToolDiff { .. }
            | UiEvent::ToolSource { .. }
            | UiEvent::ToolEnded { .. }
            | UiEvent::ToolStepEnded { .. }
            | UiEvent::TodoChanged { .. }
            | UiEvent::ActivityChanged { .. }
            | UiEvent::ProviderPhaseChanged { .. }
            | UiEvent::RetryScheduled { .. }
            | UiEvent::CompactionState { .. }
            | UiEvent::CompactionCompleted
            | UiEvent::QuestionRequired { .. }
            | UiEvent::InputRequired { .. }
            | UiEvent::ApprovalRequired { .. }
            | UiEvent::InteractionAcknowledged { .. }
            | UiEvent::UsagePartial { .. }
            | UiEvent::Usage { .. }
            | UiEvent::UsageBreakdown { .. }
            | UiEvent::UsageEstimate { .. }
            | UiEvent::UsageEstimateForRun { .. }
            | UiEvent::ContextTelemetry { .. }
            | UiEvent::CacheDriftDetected { .. }
            | UiEvent::SpeculativeCompactionReady { .. }
            | UiEvent::RequestCompleted { .. }
            | UiEvent::UserMessageAdded { .. }
            | UiEvent::RunCompleted { .. }
            | UiEvent::PromptRunCompleted { .. }
            | UiEvent::RunStopped { .. }
            | UiEvent::PromptRunStopped { .. }
            | UiEvent::RunFailed {
                run_id: Some(_),
                ..
            }
            | UiEvent::PromptRunFailed { .. }
            | UiEvent::RunCancelled { .. }
            | UiEvent::PromptRunCancelled { .. }
    )
}

/// A mensagem que esperava a execução volta para a fila do app (sai da conversa, que a mostra de
/// novo quando ela for): quando o motor caiu, ou quando a pessoa a escreveu com a execução que o
/// motor começou sozinho à vista (`queued`). `always`: a execução não foi parada pela pessoa.
/// As mensagens em trânsito que o Slim não chegou a receber voltam sempre (como o terminal
/// devolve à fila as que a execução não entregou).
pub(super) fn requeue(run: &mut Run, sub: &Sub, always: bool) {
    for text in std::mem::take(&mut run.st.steers)
        .into_iter()
        .chain(std::mem::take(&mut run.st.steer_backlog))
    {
        sub.say(AgentEvent::Requeue { text, shown: false });
    }
    if (always || run.queued)
        && let Some(req) = run.after.take()
    {
        sub.say(AgentEvent::Requeue {
            text: req.prompt,
            shown: true,
        });
    }
}

/// Os comandos a mandar ao Slim. Depois do fim da execução, uma mensagem em trânsito não vai
/// (o Slim a responderia sem execução, tarde demais): fica guardada e volta para a fila no fim, ou
/// vai com a próxima mensagem desta mesma execução.
pub(super) fn take_commands(st: &mut State) -> Vec<UiCommand> {
    let cmds = std::mem::take(&mut st.cmds);
    if st.end.is_none() {
        return cmds;
    }
    let mut out = Vec::with_capacity(cmds.len());
    for c in cmds {
        match c {
            UiCommand::Steer(text) => {
                if let Some(i) = st.steers.iter().rposition(|t| *t == text) {
                    st.steers.remove(i);
                }
                st.steer_backlog.push(text);
            }
            c => out.push(c),
        }
    }
    out
}

/// Zera o que é de uma mensagem antes de mandar outra na mesma execução.
pub(super) fn reset_for_prompt(st: &mut State) {
    st.end = None;
    st.run_id = None;
    st.skip_cancelled_run = false;
    st.ended_run_id = None;
    st.ended_admission = None;
    st.running = false;
    st.echo = false;
    st.refused = None;
    st.ours = false;
    st.busy = false;
    st.gate = None;
    st.pending_model = None;
    st.pending_thinking = None;
    st.pending_fast = None;
    st.live_busy_expected = 0;
    st.commit_options = false;
    st.options_refused = false;
    st.admission = None;
    st.compact = false;
    st.shell.pending = None;
    st.shell.ran = false;
    st.shell.note = None;
    // Clear per-run token totals, tool state, and pending questions across `run.after` transitions (`PL-5`).
    st.usage.tokens = (0, 0);
    st.usage.breakdown_input = 0;
    st.usage.breakdown_output = 0;
    st.usage.subagent_tokens = 0;
    st.usage.cache_read = 0;
    st.usage.last_compaction = None;
    st.usage.context_updates.clear();
    st.tools.outputs.clear();
    st.tools.todo_calls.clear();
    st.tools.pages.clear();
    st.tools.held.clear();
    st.tools.deferred = None;
    st.tools.edit_stats.clear();
    st.tools.live_tools.clear();
    st.asks.clear();
    st.answered.clear();
    st.activity = None;
    st.paused = false;
    st.shown.clear();
    st.text_ended = false;
    st.thinking_ended = false;
    st.jobs = None;
}

/// A lista do `/mcp` em português, um servidor por linha.
pub(super) fn mcp_lines(servers: &[McpServerView]) -> String {
    if servers.is_empty() {
        return "Nenhum servidor MCP configurado para este projeto.".into();
    }
    let mut out = String::from("Servidores MCP:");
    for s in servers {
        let status = match s.status {
            McpStatusView::Disabled => "desativado",
            McpStatusView::Disconnected => "desconectado",
            McpStatusView::Connecting => "conectando",
            McpStatusView::Ready => "conectado",
            McpStatusView::Failed => "falhou",
            McpStatusView::Untrusted => "bloqueado: o projeto ainda não é confiável (/mcp trust)",
            McpStatusView::NeedsAuth => "precisa entrar (/mcp login NOME)",
        };
        out.push_str(&format!("\n• {} ({}) · {status}", s.name, s.transport));
        if let Some(n) = s.tools {
            out.push_str(&format!(
                " · {n} ferramenta{}",
                if n == 1 { "" } else { "s" }
            ));
        }
        if let Some(e) = s.error.as_deref().filter(|e| !e.trim().is_empty()) {
            out.push_str(&format!(" · {}", e.lines().next().unwrap_or("")));
        }
    }
    out
}

/// O agente de teste: sempre a mesma conversa curta (sessão, texto, um comando e o fim), sem
/// rede nem custo.
pub(super) fn mock(req: &RunRequest, tx: &Sender<AgentEvent>) {
    let first = req.prompt.lines().next().unwrap_or("");
    let events = [
        AgentEvent::SessionId("mock-session-1".into()),
        AgentEvent::Text("Vou listar os arquivos do projeto.".into()),
        AgentEvent::ToolStart {
            id: "t1".into(),
            name: "Bash".into(),
            input: "{\n  \"command\": \"ls\"\n}".into(),
        },
        AgentEvent::ToolEnd {
            id: "t1".into(),
            output: "Cargo.toml\nsrc".into(),
            is_error: false,
        },
        AgentEvent::Text(format!("Recebi: {first}")),
        AgentEvent::Done {
            summary: "1,2 s, 2 passos".into(),
            is_error: false,
        },
        AgentEvent::Exited {
            code: Some(0),
            stderr_tail: String::new(),
        },
    ];
    for ev in events {
        if tx.send(ev).is_err() {
            break;
        }
    }
    crate::agent::wake();
}

/// Ver `agent::spawn_silent`: não manda nada e termina com qualquer pedido (parar, fechar) ou
/// depois de `seconds`.
pub fn spawn_silent(seconds: u32) -> std::io::Result<RunHandle> {
    let (_tx, rx) = channel();
    let (ctl_tx, ctl_rx) = channel::<Ctl>();
    let done = DoneSignal::new();
    let control = Control {
        tx: Some(ctl_tx),
        done: done.clone(),
        wake: Arc::new(Mutex::new(None)),
    };
    std::thread::Builder::new()
        .name("slim-desktop-calado".into())
        .spawn(move || {
            let _ = ctl_rx.recv_timeout(Duration::from_secs(seconds.into()));
            done.mark_done();
        })?;
    Ok(RunHandle::new(rx, control))
}
