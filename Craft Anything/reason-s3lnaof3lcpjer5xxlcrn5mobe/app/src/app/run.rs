use super::*;

impl App {
    pub fn new(store: Store, state_path: Option<PathBuf>, notice: Option<String>) -> Self {
        // Só pré-semeia `initial_revs` para sessões intactas desde o carregamento (`rev == 0`);
        // sessões migradas em `load()` (`rev > 0`) continuam sendo gravadas no primeiro save.
        let initial_revs: HashMap<u64, u64> = store
            .sessions
            .iter()
            .filter(|s| s.rev == 0)
            .map(|s| (s.id, s.rev))
            .collect();
        let mut a = App {
            store,
            save: SaveState::new(state_path, initial_revs),
            composer: String::new(),
            draft_project: None,
            sidebar: SidebarSearch::default(),
            dlg: DialogState::default(),
            runs: HashMap::new(),
            closing: HashMap::new(),
            waiting: HashMap::new(),
            asks: HashMap::new(),
            always: HashSet::new(),
            tray_open: HashMap::new(),
            tool_facts: HashMap::new(),
            codemode_summaries: HashMap::new(),
            work_group_cache: HashMap::new(),
            plan_visible_cache: HashMap::new(),
            ws: WsState::default(),
            toasts: Vec::new(),
            theme: ThemeAnim::default(),
            drawn: Drawn::default(),
            queued: HashMap::new(),
            queue_held: HashSet::new(),
            recover: HashMap::new(),
            close_confirmed: false,
            activity: HashMap::new(),
            stopping: HashSet::new(),
            live_tail: HashMap::new(),
            new_from: None,
            paused: HashMap::new(),
            swarm: SwarmState::new(crate::swarm::engine::root()),
            poll: None,
            auto_open: HashSet::new(),
            auto_closed: HashSet::new(),
            user_toggled_work: HashSet::new(),
            chat_pinned: HashMap::new(),
            chat_scroll_prev: HashMap::new(),
            user_name: user_name(),
            user_initials: String::new(),
            watch: HashMap::new(),
            clock0: Instant::now(),
            view_key: None,
            view_project: None,
            drafts: HashMap::new(),
            project_drafts: HashMap::new(),
            view_since: 0.0,
            panel_swarm: false,
            panel_since: 0.0,
            model_menu: ModelMenu::default(),
            popup_seen: HashMap::new(),
            zoom_applied: 0.0,
            attention: false,
            prewarm_mark: (false, false, Instant::now()),
            notices: Vec::new(),
            toast_layers: Vec::new(),
            archiving: HashMap::new(),
            // Nos testes nada toca o login de verdade nem inicia o motor.
            accounts: crate::accounts::Accounts::new(cfg!(test)),
            logos: HashMap::new(),
            comp: ComposerState::default(),
            cycle_mode: false,
            tcache: TranscriptCache::default(),
            fs_seen: Default::default(),
            spend: Default::default(),
            jobs_dismissed: HashMap::new(),
            jobs_show_done: HashMap::new(),
            backdrop: BackdropState::new(store::data_dir().join("wallpapers"), None),
            mode_hints: HashMap::new(),
            handoffs: HashMap::new(),
            pending_mode_marker: HashMap::new(),
            mcp_ui: mcp::McpUiState::default(),
            subagent_ui: subagents::SubagentUiState::default(),
            slide_pending: 0.0,
            glyph_warm_step: Some(0),
            glyph_warm_scale: 0,
            ws_saved: HashMap::new(),
            term: Terminals::default(),
            awake: crate::awake::AwakeGuard::new(),
            review: review::ReviewState::default(),
            lanes: lanes::LaneUiState::default(),
            assist: assist::AssistState::default(),
        };
        a.user_initials = initials(&a.user_name);
        if let Some(n) = notice {
            a.toast(n);
        }
        a.load_swarms();
        a.restore_queues();
        if !cfg!(test) {
            a.prewarm_selected();
        }
        a
    }

    /// Ao abrir: as filas guardadas voltam pausadas, com um aviso na conversa (como a fila que o
    /// Slim recupera no terminal). A pessoa confere e manda pela própria fila.
    pub(in crate::app) fn restore_queues(&mut self) {
        let saved: Vec<(u64, Vec<String>)> = self
            .store
            .sessions
            .iter()
            .filter(|s| !s.queued.is_empty())
            .map(|s| (s.id, s.queued.clone()))
            .collect();
        for (sid, items) in saved {
            let n = items.len();
            self.queued.insert(sid, items);
            self.queue_held.insert(sid);
            let what = plural(n, "mensagem", "mensagens");
            self.push_status(sid, format!("A fila desta conversa voltou pausada ({what}): não chegou ao agente antes de o app fechar. Confira e toque em Enviar na fila para seguir."), false);
        }
    }

    /// O que há no caminho (pasta, arquivo ou nada), perguntado ao disco no máximo uma vez a cada
    /// `FS_KIND_TTL`: a tela pergunta isso a cada quadro, e cada pergunta era uma chamada ao sistema.
    pub(in crate::app) fn fs_kind(&self, path: &Path) -> FsKind {
        let mut seen = self.fs_seen.borrow_mut();
        if let Some((at, kind)) = seen.get(path)
            && at.elapsed() < FS_KIND_TTL
        {
            return *kind;
        }
        let kind = match std::fs::metadata(path) {
            Ok(m) if m.is_dir() => FsKind::Dir,
            Ok(m) if m.is_file() => FsKind::File,
            Ok(_) => FsKind::Other,
            Err(_) => FsKind::Missing,
        };
        if seen.len() >= 256 {
            seen.clear();
        }
        seen.insert(path.to_path_buf(), (Instant::now(), kind));
        kind
    }

    /// Tokens e custo (US$) somados da sessão, lidos das linhas de fim de turno.
    pub(crate) fn session_spend(&self, sid: u64) -> (u64, f64) {
        let Some(s) = self.store.session(sid) else {
            return (0, 0.0);
        };
        let mut map = self.spend.borrow_mut();
        if map.len() >= SPEND_SESSIONS_MAX && !map.contains_key(&sid) {
            map.clear();
        }
        let start = s.spend_msg_offset.min(s.messages.len());
        map.entry(sid).or_default().sync(&s.messages[start..], s.rev)
    }

    pub(in crate::app) fn sync_saved_queues(&mut self) {
        let mut changed = false;
        for s in self.store.sessions.iter_mut() {
            let want = self
                .waiting
                .get(&s.id)
                .into_iter()
                .chain(self.queued.get(&s.id).into_iter().flatten());
            if !s.queued.iter().eq(want.clone()) {
                let s = std::sync::Arc::make_mut(s);
                s.queued = want.cloned().collect();
                s.rev = s.rev.wrapping_add(1);
                changed = true;
            }
        }
        if changed {
            self.mark_dirty();
        }
    }

    /// Aviso rápido de informação; confirmações e falhas dizem o ícone em `toast_with`.
    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast_with(msg, ToastIcon::Info, None);
    }

    pub(crate) fn toast_error(&mut self, msg: impl Into<String>) {
        self.toast_with(msg, ToastIcon::Error, None);
    }

    pub(crate) fn toast_result<T, E: std::fmt::Display>(&mut self, res: Result<T, E>) -> Option<T> {
        match res {
            Ok(v) => Some(v),
            Err(e) => {
                self.toast_error(e.to_string());
                None
            }
        }
    }

    pub(crate) fn toast_with(
        &mut self,
        msg: impl Into<String>,
        icon: ToastIcon,
        action: Option<(&'static str, ToastAction)>,
    ) {
        self.toasts.push(Toast {
            msg: msg.into(),
            born: Instant::now(),
            paused: Duration::ZERO,
            icon,
            action,
        });
    }

    pub fn mark_dirty(&mut self) {
        self.save.dirty = true;
    }

    /// Salva já, nesta thread (ao fechar o app). Se há `Saver` ativo com cache de revisões,
    /// despacha o último retrato por ele e aguarda encerrar, gravando só as sessões alteradas.
    pub fn save_now(&mut self) {
        self.sync_saved_queues();
        let mut flushed = false;
        if let Some(saver) = self.save.saver.take() {
            let push_ok =
                self.save.state_path.is_none() || saver.write_store(self.store.clone()).is_ok();
            match saver.finish() {
                Some(Err(e)) => eprintln!("slim-desktop: não consegui salvar: {e}"),
                Some(Ok(())) if push_ok => flushed = true,
                _ => {}
            }
        }
        if !flushed
            && let Some(p) = self.save.state_path.clone()
            && let Err(e) = store::save(&p, &self.store)
        {
            self.toast_error(format!("Não consegui salvar: {e}"));
            self.save.last_save = Instant::now();
            return;
        }
        self.save.dirty = false;
        self.save.last_save = Instant::now();
    }

    /// Salva sem segurar a tela: tira um retrato rápido e serializa + grava em outra thread.
    pub(in crate::app) fn save_soon(&mut self) {
        self.save.last_save = Instant::now();
        let Some(path) = self.save.state_path.clone() else {
            self.save.dirty = false;
            return;
        };
        let snapshot = self.store.clone();
        let initial_revs = std::mem::take(&mut self.save.initial_revs);
        // Sem a thread (não abriu ou caiu), serializa e grava aqui mesmo.
        if let Err(snapshot) = self
            .save
            .saver
            .get_or_insert_with(|| Saver::start(path.clone(), initial_revs))
            .write_store(snapshot)
            && let Err(e) = store::save(&path, &snapshot)
        {
            self.save.failed = true;
            self.toast_error(format!("Não consegui salvar: {e}"));
            return;
        }
        self.save.dirty = false;
        self.save.failed = false;
    }

    /// Erro de uma gravação feita por fora: avisa e tenta de novo no próximo salvamento.
    pub(in crate::app) fn check_saved(&mut self) {
        let failed = self.save.saver.as_ref().and_then(|s| s.failed());
        if let Some(e) = failed {
            self.save.dirty = true;
            self.save.failed = true;
            self.toast_error(format!("Não consegui salvar: {e}"));
        }
    }

    pub fn selected_project_id(&self) -> Option<u64> {
        self.store
            .selected_session
            .and_then(|s| self.store.session(s))
            .map(|s| s.project_id)
            .or(self.draft_project)
            .or_else(|| self.store.projects.first().map(|p| p.id))
    }

    pub fn prewarm_selected(&self) {
        if let Some(id) = self.store.selected_session
            && let Some(req) = self.prewarm_request(id)
        {
            crate::slim::prewarm(req);
        }
    }

    pub(in crate::app) fn poll_cache_keep_alive(&mut self, ctx: &egui::Context, focused: bool) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        if self.busy(sid) {
            return;
        }
        let has_draft = !self.composer.trim().is_empty();
        // Aquece quando o foco volta, na primeira tecla e, com rascunho longo, de tempos em
        // tempos: nunca a cada quadro, porque cada disparo abre uma thread.
        let (was_focused, had_draft, last) = self.prewarm_mark;
        if (focused && !was_focused)
            || (has_draft && !had_draft)
            || (self.composer.trim().len() >= 24 && last.elapsed() > Duration::from_secs(15))
        {
            self.prewarm_selected();
            self.prewarm_mark.2 = Instant::now();
        }
        (self.prewarm_mark.0, self.prewarm_mark.1) = (focused, has_draft);
        let Some(s) = self.store.session(sid) else {
            return;
        };
        if s.agent_session_kind != Some(AgentKind::Slim) {
            return;
        }
        let Some(aid) = s.agent_session.as_deref() else {
            return;
        };
        if let Some(cwd) = self.run_cwd(s)
            && let Some(wait) = crate::slim::maybe_keep_alive(&cwd, aid, focused, has_draft)
        {
            ctx.request_repaint_after(wait);
        }
    }

    pub fn select_session(&mut self, id: u64) {
        self.store.selected_session = Some(id);
        self.subagent_ui.focus = None;
        if let Some(s) = self.store.session_mut(id) {
            s.unread = false;
            let pid = s.project_id;
            self.draft_project = Some(pid);
        }
        self.mark_dirty();
        if let Some(req) = self.prewarm_request(id) {
            crate::slim::prewarm(req);
        }
    }

    /// Monta um pedido somente leitura para pré-aquecer o motor/conexão ao selecionar a conversa
    pub(in crate::app) fn build_request(
        &self,
        session: &store::Session,
        project: &Project,
        prompt: String,
        resume: Option<String>,
        provider: String,
    ) -> RunRequest {
        let model = session
            .model_override
            .clone()
            .unwrap_or_else(|| project.model.clone());
        let effort = self.run_effort(project, &model);
        let autonomy = session.autonomy_override.unwrap_or(project.autonomy);
        let swarm = session.swarm.clone().and_then(|l| self.swarm_run(&l));
        RunRequest {
            kind: project.agent,
            cwd: self
                .run_cwd(session)
                .unwrap_or_else(|| project.path.clone()),
            prompt,
            resume,
            model,
            effort,
            autonomy,
            swarm,
            provider,
            show_thinking: self.store.settings.show_thinking,
            anthropic_fast: self.store.settings.anthropic_fast,
        }
    }

    /// (sem trocar o provedor global do Slim nem mostrar avisos).
    pub(in crate::app) fn prewarm_request(&self, sid: u64) -> Option<RunRequest> {
        if self.accounts.offline || self.busy(sid) {
            return None;
        }
        let session = self.store.session(sid)?;
        let project = self.store.project(session.project_id)?;
        if project.agent != AgentKind::Slim {
            return None;
        }
        if !project.provider.is_empty()
            && self.accounts.active.is_some()
            && let Some(want) = crate::accounts::by_key(&project.provider)
            && !self.accounts.is_connected(want)
        {
            return None;
        }
        let resume = match (&session.agent_session, session.agent_session_kind) {
            (Some(id), Some(AgentKind::Slim)) => Some(id.clone()),
            _ => None,
        };
        let provider = if !project.provider.is_empty() {
            project.provider.clone()
        } else {
            self.accounts
                .active
                .map(|p| crate::accounts::meta(p).store_key.to_string())
                .unwrap_or_default()
        };
        Some(self.build_request(session, project, String::new(), resume, provider))
    }

    pub fn new_session_in(&mut self, project_id: u64) {
        // Abre a tela de nova sessão; a sessão só nasce quando a primeira mensagem é enviada.
        let prev_key = self.view_key.or(Some(self.store.selected_session));
        let prev_proj = if prev_key == Some(None) {
            self.view_project.or_else(|| self.selected_project_id())
        } else {
            self.view_project
        };
        self.store.selected_session = None;
        self.draft_project = Some(project_id);
        if prev_key != Some(None) || prev_proj != Some(project_id) {
            self.swap_draft_for(prev_key, prev_proj, None, Some(project_id));
            self.view_key = Some(None);
            self.view_project = Some(project_id);
        }
    }

    pub fn create_project(
        &mut self,
        name: &str,
        path: PathBuf,
        agent: AgentKind,
        autonomy: Autonomy,
    ) -> u64 {
        let id = self.store.add_project(name, path, agent, autonomy);
        self.new_session_in(id);
        self.mark_dirty();
        id
    }

    // ---------- harness ----------

    /// Envia o texto do campo de mensagem para a sessão aberta (ou cria uma nova).
    pub fn submit_composer(&mut self) {
        let mut text = self.message_text();
        let has_handoff = self
            .store
            .selected_session
            .is_some_and(|s| self.handoffs.contains_key(&s));
        if text.is_empty() && !has_handoff {
            return;
        }
        if text.is_empty() && has_handoff {
            text = "Siga de onde paramos.".to_string();
        }
        let sid = match self.store.selected_session {
            Some(s) if self.store.session(s).is_some() => s,
            _ => {
                let Some(pid) = self.selected_project_id() else {
                    self.toast("Adicione um projeto antes de conversar.");
                    return;
                };
                let s = self.store.add_session(pid);
                self.store.selected_session = Some(s);
                s
            }
        };
        if self.busy(sid) {
            self.toast("O agente ainda está trabalhando nesta sessão.");
            return;
        }
        self.composer.clear();
        self.comp.attachments.clear();
        // A pessoa voltou a mandar: a fila que esperava por ela segue depois desta mensagem.
        self.queue_held.remove(&sid);
        self.send(sid, text);
    }

    /// Ao trocar de sessão, o que estava no campo fica guardado com a sessão de onde se saiu e
    /// volta o rascunho da que abriu (assim nada vai para a conversa errada).
    #[cfg(test)]
    pub(in crate::app) fn swap_draft(&mut self, from: Option<Option<u64>>, to: Option<u64>) {
        self.swap_draft_for(from, self.view_project, to, self.draft_project);
    }

    fn swap_draft_for(
        &mut self,
        from: Option<Option<u64>>,
        from_project: Option<u64>,
        to: Option<u64>,
        to_project: Option<u64>,
    ) {
        if let Some(from) = from {
            let draft = (
                std::mem::take(&mut self.composer),
                std::mem::take(&mut self.comp.attachments),
            );
            let empty = draft.0.trim().is_empty() && draft.1.is_empty();
            match (from, from_project) {
                (None, Some(pid)) => {
                    if empty {
                        self.project_drafts.remove(&pid);
                    } else {
                        self.project_drafts.insert(pid, draft);
                    }
                }
                _ => {
                    if empty {
                        self.drafts.remove(&from);
                    } else {
                        self.drafts.insert(from, draft);
                    }
                }
            }
        }
        let restored = match (to, to_project) {
            (None, Some(pid)) => self.project_drafts.remove(&pid),
            _ => self.drafts.remove(&to),
        };
        if let Some((text, files)) = restored {
            self.composer = text;
            self.comp.attachments = files;
        }
    }

    /// O que vai para o agente: os anexos como `@caminho` na frente e o texto do campo.
    pub(in crate::app) fn message_text(&self) -> String {
        let mut out = String::new();
        for a in &self.comp.attachments {
            out.push('@');
            out.push_str(a);
            out.push(' ');
        }
        out.push_str(self.composer.trim());
        out.trim().to_string()
    }

    /// Anexa arquivos à próxima mensagem; o caminho fica relativo à pasta de trabalho quando dá.
    pub(in crate::app) fn attach_paths(
        &mut self,
        pid: u64,
        files: impl IntoIterator<Item = PathBuf>,
    ) {
        let Some(proj) = self.store.project(pid).cloned() else {
            return;
        };
        let ws_dir = self.active_workspace_dir(&proj);
        for f in files {
            let shown = rel_to_workspace(&f, &ws_dir, &proj.path);
            if !shown.is_empty() && !self.comp.attachments.contains(&shown) {
                self.comp.attachments.push(shown);
            }
        }
    }

    /// Autonomia efetiva da conversa (ou padrão do projeto na tela de nova sessão), já ajustada
    /// aos níveis que o agente do projeto distingue.
    pub(in crate::app) fn effective_autonomy(&self, sid: Option<u64>, pid: u64) -> Autonomy {
        let Some(pr) = self.store.project(pid) else {
            return Autonomy::ReadOnly;
        };
        let raw = sid
            .and_then(|id| self.store.session(id))
            .and_then(|s| s.autonomy_override)
            .unwrap_or(pr.autonomy);
        raw.shown_for(pr.agent)
    }

    /// Troca o modo: dentro de uma conversa vale só para ela (`autonomy_override`), sem afetar
    /// outras sessões do projeto; na tela de nova sessão atualiza o padrão do projeto.
    pub(in crate::app) fn set_autonomy(&mut self, sid: Option<u64>, pid: u64, next: Autonomy) {
        let Some(kind) = self.store.project(pid).map(|pr| pr.agent) else {
            return;
        };
        let next = next.shown_for(kind);
        let prev = self.effective_autonomy(sid, pid);
        if prev == next {
            return;
        }
        self.comp.mode_changed_at = Some(Instant::now());
        if let Some(sid) = sid {
            if let Some(s) = self.store.session_mut(sid) {
                s.autonomy_override = Some(next);
            }
            self.mark_dirty();
            self.sync_session_engine_mode(sid);
            let has_tools = self
                .store
                .session(sid)
                .is_some_and(|s| s.messages.iter().any(|m| matches!(m, Msg::Tool { .. })));
            let jobs = self.session_jobs(sid);
            // Se voltou ao modo anterior antes de enviar, dispensa a faixa contextual.
            if self.mode_hints.get(&sid).is_some_and(|h| h.from == next) {
                self.mode_hints.remove(&sid);
                self.pending_mode_marker.remove(&sid);
            } else if should_suggest_mode_handoff(prev, next, has_tools, jobs) {
                let origin = self.mode_hints.get(&sid).map_or(prev, |h| h.from);
                self.mode_hints.insert(
                    sid,
                    ModeTransitionHint {
                        from: origin,
                        to: next,
                    },
                );
                self.pending_mode_marker.insert(sid, next);
            } else if has_tools && (prev == Autonomy::Code) != (next == Autonomy::Code) {
                self.pending_mode_marker.insert(sid, next);
            }
        } else {
            if let Some(pr) = self.store.project_mut(pid) {
                pr.autonomy = next;
            }
            self.mark_dirty();
            self.sync_engine_modes(pid);
        }
    }

    /// ⇧Tab no campo de mensagem: o próximo modo que o agente do projeto distingue.
    pub(in crate::app) fn cycle_autonomy(&mut self, sid: Option<u64>, pid: u64) {
        let Some(kind) = self.store.project(pid).map(|pr| pr.agent) else {
            return;
        };
        let choices = kind.autonomy_choices();
        let now = self.effective_autonomy(sid, pid);
        let at = choices.iter().position(|a| *a == now).unwrap_or(0);
        let next = choices[(at + 1) % choices.len()];
        self.set_autonomy(sid, pid, next);
    }

    /// `/mode auto|read-only|plan|code`, como no terminal: troca o modo desta conversa (o mesmo do
    /// seletor do campo e do ⇧Tab). Sem modo, ou com um que não existe, diz o uso.
    pub(in crate::app) fn mode_command(&mut self, sid: u64, text: String) {
        let Some(pid) = self.store.session(sid).map(|s| s.project_id) else {
            return;
        };
        let kind = self
            .store
            .project(pid)
            .map_or(AgentKind::Slim, |pr| pr.agent);
        let arg = text.split_whitespace().nth(1).unwrap_or("");
        match mode_arg(arg).filter(|a| kind.autonomy_choices().contains(a)) {
            Some(a) => {
                self.set_autonomy(Some(sid), pid, a);
                self.toast(format!("Modo desta conversa: {}", a.short()));
            }
            None => {
                self.push_command(sid, text);
                self.push_status(sid, "Uso: /mode auto|read-only|plan|code".into(), false);
            }
        }
    }

    /// O modo do Slim desta conversa agora: a autonomia dela (ou a do projeto); agente de swarm
    /// fica no automático (ver `slim::engine_mode`).
    pub(in crate::app) fn session_mode(&self, sid: u64) -> slim_core::OperatingMode {
        let s = self.store.session(sid);
        let autonomy = s
            .and_then(|s| {
                Some(
                    s.autonomy_override
                        .unwrap_or(self.store.project(s.project_id)?.autonomy),
                )
            })
            .unwrap_or(Autonomy::ReadOnly);
        crate::slim::engine_mode(autonomy, s.is_some_and(|s| s.swarm.is_some()))
    }

    /// Sincroniza apenas o motor de uma sessão específica (troca de modo por conversa).
    pub(in crate::app) fn sync_session_engine_mode(&self, sid: u64) {
        if let Some((id, cwd)) = self.slim_session(sid) {
            crate::slim::set_mode(&cwd, &id, self.session_mode(sid));
        }
    }

    /// O modo padrão do projeto mudou: sincroniza apenas as conversas que herdam o padrão do
    /// projeto (`autonomy_override.is_none()`), preservando quem escolheu um modo próprio.
    pub(in crate::app) fn sync_engine_modes(&self, pid: u64) {
        let Some(pr) = self.store.project(pid) else {
            return;
        };
        if pr.agent != AgentKind::Slim {
            return;
        }
        for s in self
            .store
            .sessions
            .iter()
            .filter(|s| s.project_id == pid && s.autonomy_override.is_none())
        {
            if let Some((id, cwd)) = self.slim_session(s.id) {
                crate::slim::set_mode(&cwd, &id, self.session_mode(s.id));
            }
        }
    }

    /// Comandos em segundo plano rodando no motor desta conversa.
    pub(in crate::app) fn session_jobs(&self, sid: u64) -> usize {
        self.slim_session(sid)
            .map_or(0, |(id, cwd)| crate::slim::jobs(&cwd, &id).len())
    }

    /// Fechar a janela com comandos em segundo plano rodando: pergunta antes, porque eles param
    /// junto (no terminal o Slim também pede confirmação para sair com jobs).
    pub fn guard_close(&mut self, ctx: &egui::Context) {
        if self.close_confirmed || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let jobs = crate::slim::running_jobs();
        if jobs == 0 {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.dlg.dialog = Some(Dialog::CloseApp { jobs });
        ctx.request_repaint();
    }

    /// O agente trabalha nesta sessão, ou a próxima mensagem já espera o anterior sair.
    pub(in crate::app) fn busy(&self, sid: u64) -> bool {
        self.runs.contains_key(&sid) || self.waiting.contains_key(&sid)
    }

    /// Resumo, arquivos, linhas e tarefas de um passo, lidos da entrada uma vez só. As mensagens
    /// só crescem no fim e a entrada de um passo não muda; o tamanho confere que é o mesmo passo.
    pub(in crate::app) fn facts(
        &mut self,
        sid: u64,
        idx: usize,
        name: &str,
        input: &str,
    ) -> std::sync::Arc<ToolFacts> {
        if let Some(f) = self.tool_facts.get(&(sid, idx))
            && f.key == (name.len(), input.len())
        {
            return f.clone();
        }
        if self.tool_facts.len() > TOOL_FACTS_MAX {
            self.tool_facts.clear();
        }
        let f = std::sync::Arc::new(ToolFacts::read(name, input));
        self.tool_facts.insert((sid, idx), f.clone());
        f
    }

    pub fn send(&mut self, sid: u64, text: String) {
        if let Some(instructions) = compact_args(&text) {
            let instructions = instructions.to_string();
            self.compact(sid, text, instructions);
            return;
        }
        if let Some((background, command)) = bang_command(&text) {
            let command = command.to_string();
            self.bang(sid, text, background, command);
            return;
        }
        if let Some(name) = native_slash(&text) {
            let name = name.to_string();
            self.native_command(sid, text, &name);
            return;
        }
        let forced_subagents = subagents::subagents_task(&text).map(str::to_string);
        if forced_subagents.as_deref() == Some("") {
            self.push_status(sid, "Escreva a tarefa depois de /subagents (ex.: /subagents analise os módulos em paralelo).".into(), false);
            return;
        }
        let model = self.turn_model(sid);
        let handoff = self.handoffs.remove(&sid);
        self.mode_hints.remove(&sid);
        let mode_marker = self.pending_mode_marker.remove(&sid);
        self.dismiss_finished_subagents(sid);
        // Comandos já concluídos de turnos anteriores saem da barra ao enviar nova mensagem (evita acúmulo).
        if let Some((agent_sid, cwd)) = self
            .store
            .session(sid)
            .and_then(|s| Some((s.agent_session.clone()?, self.run_cwd(s)?)))
        {
            let (_, done_prev) = crate::slim::jobs_snapshot(&cwd, &agent_sid);
            if !done_prev.is_empty() {
                let dismissed = self.jobs_dismissed.entry(sid).or_default();
                for j in done_prev {
                    dismissed.insert(j.id);
                }
                self.jobs_show_done.remove(&sid);
            }
        }
        self.maybe_auto_lane(sid, &text);
        let now_ms = store::now_ms();
        let Some(s) = self.store.session_mut(sid) else {
            return;
        };
        if s.messages.is_empty() && s.swarm.is_none() {
            let base_title = if let Some(h) = &handoff
                && (text.trim().is_empty() || text.trim() == "Siga de onde paramos.")
            {
                h.from_title.as_str()
            } else {
                text.strip_prefix(SWARM_COMMAND)
                    .or_else(|| text.strip_prefix(SUBAGENTS_COMMAND))
                    .unwrap_or(&text)
                    .trim()
            };
            s.title = store::title_from(base_title);
        }
        if let Some(m) = mode_marker
            && !s.messages.is_empty()
        {
            s.messages.push(Msg::Status {
                text: format!("{MODE_SWITCH_PREFIX}{}", m.short()),
                is_error: false,
                at_ms: now_ms,
            });
        }
        s.messages.push(Msg::User {
            text: text.clone(),
            at_ms: now_ms,
            model,
        });
        s.acted(now_ms);
        self.chat_pinned.insert(sid, true);
        self.store.settings.sent_count = self.store.settings.sent_count.saturating_add(1);
        self.mark_dirty();
        // `/swarm`: esta sessão vira o coordenador; nos agentes, a sua mensagem os acorda.
        let Some(prompt) = self.swarm_on_send(sid, &text) else {
            return;
        };
        let prompt = match forced_subagents {
            Some(task) => subagents::compose_subagents_prompt(&task),
            None => prompt,
        };
        let prompt = match handoff {
            Some(h) => compose_handoff_prompt(&h, &prompt),
            None => prompt,
        };
        self.backdrop.beat(BackdropBeat::Send, [0.5, 0.88]);
        self.start_run(sid, prompt);
    }

    /// Um comando da pessoa entra na conversa como as mensagens (sem contar como mensagem enviada).
    pub(in crate::app) fn push_command(&mut self, sid: u64, text: String) {
        let model = self.turn_model(sid);
        let Some(s) = self.store.session_mut(sid) else {
            return;
        };
        s.messages.push(Msg::User {
            text,
            at_ms: store::now_ms(),
            model,
        });
        s.acted(store::now_ms());
        self.mark_dirty();
    }

    /// A sessão do Slim desta conversa e a pasta onde ela roda, se o Slim já abriu uma.
    pub(in crate::app) fn slim_session(&self, sid: u64) -> Option<(String, PathBuf)> {
        let s = self.store.session(sid)?;
        let project = self.store.project(s.project_id)?;
        if project.agent != AgentKind::Slim || s.agent_session_kind != Some(AgentKind::Slim) {
            return None;
        }
        Some((s.agent_session.clone()?, self.run_cwd(s)?))
    }

    /// `/compact`: o motor da conversa resume o que ela tem até aqui (sem motor aberto, o Slim
    /// abre um que retoma a sessão). Conversa que ainda não tem sessão do Slim: avisa.
    pub(in crate::app) fn compact(&mut self, sid: u64, text: String, instructions: String) {
        if self.busy(sid) || self.closing.contains_key(&sid) {
            self.enqueue(sid, text);
            return;
        }
        self.push_command(sid, text);
        if self.slim_session(sid).is_none() {
            self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem e use o /compact depois.".into(), false);
            return;
        }
        let Some(req) = self.run_request(sid, String::new()) else {
            return;
        };
        self.runs
            .insert(sid, crate::slim::compact(req, instructions));
        self.watch.insert(sid, Watch::new(self.now_s()));
    }

    /// `!comando` (roda no shell do projeto e a saída vai para o agente com a mensagem seguinte) e
    /// `!& comando` (fica rodando em segundo plano), como no terminal: só no Acesso total e no
    /// Code Mode (os modos do Slim que alteram o projeto).
    pub(in crate::app) fn bang(
        &mut self,
        sid: u64,
        text: String,
        background: bool,
        command: String,
    ) {
        if !background && (self.busy(sid) || self.closing.contains_key(&sid)) {
            self.enqueue(sid, text);
            return;
        }
        self.push_command(sid, text);
        let usage = if background {
            "Use !& COMANDO."
        } else {
            "Use !COMANDO."
        };
        let autonomy = self.store.session(sid).and_then(|s| {
            let pr = self.store.project(s.project_id)?;
            Some(
                s.autonomy_override
                    .unwrap_or(pr.autonomy)
                    .shown_for(pr.agent),
            )
        });
        let refusal = if command.is_empty() {
            Some(usage.to_string())
        } else if !matches!(autonomy, Some(Autonomy::Full | Autonomy::Code)) {
            Some(format!(
                "Comandos com {} rodam só nos modos Acesso total e Code Mode.",
                if background { "!&" } else { "!" }
            ))
        } else {
            None
        };
        if let Some(why) = refusal {
            self.push_status(sid, why, true);
            return;
        }
        if self.slim_session(sid).is_none() {
            self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem antes de usar o !.".into(), true);
            return;
        }
        let Some(req) = self.run_request(sid, String::new()) else {
            return;
        };
        if background {
            // No motor da conversa (sem motor aberto, o Slim abre um que retoma a sessão); a
            // resposta ("job_1 iniciado") chega como aviso na conversa.
            crate::slim::background_shell(req, command);
            return;
        }
        self.runs.insert(sid, crate::slim::user_shell(req, command));
        self.watch.insert(sid, Watch::new(self.now_s()));
    }

    /// Comando do próprio Slim ("/mcp", "/jobs", "/model"…): não vai para o agente (no terminal
    /// também não). O desktop atende os que tem e aponta onde ficam os outros.
    pub(in crate::app) fn native_command(&mut self, sid: u64, text: String, name: &str) {
        match name {
            "mcp" => {
                self.push_command(sid, text.clone());
                if self.slim_session(sid).is_none() {
                    self.push_status(sid, "O Slim ainda não abriu uma sessão nesta conversa: mande uma mensagem e use o /mcp depois.".into(), false);
                    return;
                }
                if let Err(usage) = crate::slim::mcp_command(&text) {
                    self.push_status(sid, usage, false);
                    return;
                }
                let Some(req) = self.run_request(sid, String::new()) else {
                    return;
                };
                // No motor da conversa (sem motor aberto, o Slim abre um que retoma a sessão); a
                // resposta (a lista, o login, a confiança) chega como aviso na conversa.
                if let Err(usage) = crate::slim::mcp(req, &text) {
                    self.push_status(sid, usage, false);
                }
            }
            "jobs" => {
                self.push_command(sid, text);
                let (jobs, done) = self
                    .slim_session(sid)
                    .map(|(id, cwd)| {
                        (
                            crate::slim::jobs(&cwd, &id),
                            crate::slim::finished_jobs(&cwd, &id),
                        )
                    })
                    .unwrap_or_default();
                self.push_status(sid, jobs_list(&jobs, &done), false);
            }
            "new" => {
                if let Some(pid) = self.store.session(sid).map(|s| s.project_id) {
                    self.new_session_in(pid);
                }
            }
            "retry" => {
                // Com a conexão pausada, o mesmo que "Tentar de novo".
                if self.paused.contains_key(&sid) && self.runs.get(&sid).is_some_and(|h| h.retry())
                {
                    self.paused.remove(&sid);
                } else {
                    self.toast("Não há conexão pausada para tentar de novo agora.");
                }
            }
            "model" | "models" => {
                self.toast("Troque o modelo e o esforço no seletor do campo de mensagem.")
            }
            "mode" => self.mode_command(sid, text),
            "login" | "logout" => {
                self.toast("Conecte e desconecte provedores em Configurações → Provedores.")
            }
            "image" => self.toast(
                "Cole a imagem no campo ou anexe pelo clipe: ela vai junto da próxima mensagem.",
            ),
            _ => self.toast(format!(
                "O /{name} é um comando do Slim no terminal e ainda não existe no Slim Desktop."
            )),
        }
    }

    /// Mensagem do quadro para um agente (não é sua: não conta como mensagem enviada).
    pub(in crate::app) fn send_from_swarm(&mut self, sid: u64, text: String) {
        let model = self.turn_model(sid);
        let Some(s) = self.store.session_mut(sid) else {
            return;
        };
        s.messages.push(Msg::User {
            text: text.clone(),
            at_ms: store::now_ms(),
            model,
        });
        s.touch(store::now_ms());
        self.mark_dirty();
        self.start_run(sid, text);
    }

    /// Começa o agente para a mensagem que já está na conversa.
    pub(in crate::app) fn start_run(&mut self, sid: u64, text: String) {
        let Some(req) = self.run_request(sid, text) else {
            return;
        };
        if self.closing.contains_key(&sid) {
            // O agente anterior já concluiu e só está saindo: começa assim que ele sair (ele
            // ainda pode estar fechando o arquivo da sessão que esta mensagem vai retomar).
            self.waiting.insert(sid, req.prompt);
            return;
        }
        let label = req.kind.label();
        match agent::spawn(req) {
            Ok(h) => {
                self.runs.insert(sid, h);
                self.watch.insert(sid, Watch::new(self.now_s()));
            }
            Err(e) => self.push_status(sid, format!("Não consegui iniciar o {label}: {e}"), true),
        }
    }

    /// O pedido ao agente para a conversa, com o modelo, o modo e a sessão dela. O Slim passa para
    /// o provedor do modelo do projeto, se preciso. `None`: não dá (o motivo já está na conversa).
    pub(in crate::app) fn run_request(&mut self, sid: u64, text: String) -> Option<RunRequest> {
        let session = self.store.session(sid)?;
        let project = self.store.project(session.project_id).cloned()?;
        let resume = match (session.agent_session.clone(), session.agent_session_kind) {
            (Some(id), Some(k)) if k == project.agent => Some(id),
            _ => None,
        };
        // O modelo do projeto é de um provedor: o Slim precisa estar nele, senão usaria o modelo
        // padrão de outro provedor sem avisar.
        let mut switched = None;
        if project.agent.is_native()
            && let Some(want) = crate::accounts::by_key(&project.provider)
        {
            self.accounts.ensure_status();
            if self.accounts.active != Some(want) {
                let name = crate::accounts::meta(want).name;
                if !self.accounts.is_connected(want) {
                    self.push_status(sid, format!("O modelo deste projeto é do provedor {name}, que não está conectado. Conecte-o em Configurações → Provedores ou escolha outro modelo."), true);
                    return None;
                }
                self.accounts.use_provider(want);
                if self.accounts.active != Some(want) {
                    let why = self
                        .accounts
                        .error
                        .as_ref()
                        .filter(|(p, _)| *p == want)
                        .map(|(_, e)| e.clone())
                        .unwrap_or_default();
                    self.push_status(
                        sid,
                        format!("Não consegui passar o Slim para o provedor {name}. {why}")
                            .trim()
                            .to_string(),
                        true,
                    );
                    return None;
                }
                // A troca vale para o Slim todo (também no terminal): não acontece calada.
                switched = Some(name);
            }
        }
        // Agentes de um swarm podem ter modelo e autonomia próprios.
        let session = self.store.session(sid)?;
        let provider = self
            .accounts
            .active
            .map(|p| crate::accounts::meta(p).store_key.to_string())
            .unwrap_or_default();
        let req = self.build_request(session, &project, text, resume, provider);
        if let Some(name) = switched {
            self.toast(format!("O Slim passou a usar {name}, o provedor do modelo deste projeto (também no terminal)."));
        }
        Some(req)
    }

    /// Cartão de um pedido do agente no fim da conversa: permissão (Permitir, Sempre nesta
    /// conversa, Recusar), pergunta ou informação (opções e resposta escrita).
    pub(in crate::app) fn ask_card(&mut self, ui: &mut Ui, sid: u64) {
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("pedido", sid)),
            self.asks.contains_key(&sid),
            MODAL_ANIM_S as f32,
        );
        let Some(ask) = self.asks.get_mut(&sid) else {
            return;
        };
        let p = self.theme.palette;
        let mut chosen: Option<(Reply, &'static str)> = None;
        let mut always = false;
        let (title, icon) = match ask.kind {
            AskKind::Approval => ("O agente pede permissão", "alert"),
            AskKind::Question => ("O agente pergunta", "ⓘ"),
            AskKind::Input => ("O agente precisa de uma informação", "ⓘ"),
        };
        announce(
            ui,
            Id::unique(("aviso-pedido", sid)),
            &format!("{title}: {}", ask.text),
        );
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_in(egui::Frame::new().inner_margin(NOTICE_MARGIN), ui, |ui| {
                notice_head(ui, &p, icon, p.text2, title, None);
                notice_body(ui, |ui| {
                    // Permissão sem marcação costuma ser o próprio comando: vai toda em fonte fixa,
                    // para ler cada caractere. Com `código` no meio, só o código vai em fonte fixa.
                    // Preso acima do campo: um pedido longo rola dentro do cartão em vez de empurrar a conversa.
                    egui::ScrollArea::vertical()
                        .id_salt(("pedido-texto", sid))
                        .max_height(ASK_TEXT_MAX_H)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if ask.kind == AskKind::Approval && !ask.text.contains('`') {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&ask.text)
                                            .font(FontId::monospace(theme::MONO))
                                            .color(p.ink),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            } else {
                                md_text(ui, &ask.text, &p, p.ink);
                            }
                        });
                    ui.add_space(theme::SPACE_M);
                    match ask.kind {
                        AskKind::Approval => {
                            ui.horizontal(|ui| {
                                if Btn::new("Permitir", Kind::Primary).show(ui, &p).clicked() {
                                    chosen = Some((Reply::Approve, "Você permitiu"));
                                }
                                if Btn::new("Sempre nesta conversa", Kind::Secondary)
                                    .show(ui, &p)
                                    .on_hover_text(
                                        "Permite este mesmo pedido sem perguntar até fechar o app",
                                    )
                                    .clicked()
                                {
                                    always = true;
                                    chosen = Some((
                                        Reply::Approve,
                                        "Você permitiu sempre nesta conversa",
                                    ));
                                }
                                // Recusar não apaga nada: botão comum, sem o vermelho de perigo.
                                if Btn::new("Recusar", Kind::Secondary).show(ui, &p).clicked() {
                                    chosen = Some((Reply::Reject, "Você recusou"));
                                }
                            });
                        }
                        AskKind::Question | AskKind::Input => {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            for (i, o) in ask.options.iter().enumerate() {
                                let (label, about) = o.split_once('\n').unwrap_or((o.as_str(), ""));
                                if option_row(ui, &p, label, about.trim()).clicked() {
                                    chosen = Some((
                                        Reply::Choice(i, label.to_string()),
                                        "Você respondeu",
                                    ));
                                }
                            }
                            ui.horizontal(|ui| {
                                let send = Btn::new("Responder", Kind::Primary)
                                    .enabled(!ask.draft.trim().is_empty());
                                let w = send.width(ui, &p) + 8.0;
                                let hint = if ask.options.is_empty() {
                                    "Sua resposta"
                                } else {
                                    "Ou escreva outra resposta"
                                };
                                let field = ui.add(
                                    TextEdit::singleline(&mut ask.draft)
                                        .desired_width(ui.available_width() - w)
                                        .margin(FIELD_PAD)
                                        .hint_text(hint),
                                );
                                let enter =
                                    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                if (send.show(ui, &p).clicked() || enter)
                                    && !ask.draft.trim().is_empty()
                                {
                                    chosen = Some((
                                        Reply::Text(ask.draft.trim().to_string()),
                                        "Você respondeu",
                                    ));
                                }
                            });
                        }
                    }
                });
            })
        });
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        if let Some((reply, verb)) = chosen
            && let Some(ask) = self.asks.remove(&sid)
        {
            if always {
                self.always.insert((sid, ask.text.clone()));
            }
            self.answer_ask(sid, ask, reply, verb);
        }
    }

    /// Conexão com o provedor pausada (as tentativas automáticas acabaram e o Slim espera, como o
    /// `/retry` do terminal): o motivo, "Tentar de novo" e "Parar". Some quando a execução anda.
    pub(in crate::app) fn pause_card(&mut self, ui: &mut Ui, sid: u64) {
        let reason = self.paused.get(&sid).cloned();
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("pausa", sid)),
            reason.is_some(),
            MODAL_ANIM_S as f32,
        );
        let Some(reason) = reason else { return };
        let p = self.theme.palette;
        let title = "A conexão com o provedor está pausada";
        let why = if reason.is_empty() {
            "As tentativas automáticas acabaram.".to_string()
        } else {
            format!("As tentativas automáticas acabaram: {reason}")
        };
        announce(
            ui,
            Id::unique(("aviso-pausa", sid)),
            &format!("{title}. {why}"),
        );
        let (mut retry, mut stop) = (false, false);
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_in(egui::Frame::new().inner_margin(NOTICE_MARGIN), ui, |ui| {
                notice_head(ui, &p, "alert", p.warning, title, None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, &why);
                    ui.add_space(theme::SPACE_M);
                    ui.horizontal(|ui| {
                        retry = Btn::new("Tentar de novo", Kind::Primary).show(ui, &p).on_hover_text("O Slim tenta de novo, respeitando o intervalo que o provedor pediu").clicked();
                        stop = Btn::new("Parar", Kind::Secondary).show(ui, &p).clicked();
                    });
                });
            })
        });
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        if retry {
            if self.runs.get(&sid).is_some_and(|h| h.retry()) {
                self.paused.remove(&sid);
            } else {
                self.toast("O agente já não está esperando.");
            }
        }
        if stop {
            self.paused.remove(&sid);
            self.stop(sid);
        }
    }

    /// A sessão do Slim desta conversa não retoma sem recuperação (o fim do arquivo ficou cortado,
    /// ou há trabalho que não terminou): o motivo e "Recuperar", que faz o `--recover` do terminal
    /// e manda de novo a mensagem que não foi. Trabalho pendente só é abandonado com confirmação.
    pub(in crate::app) fn recover_card(&mut self, ui: &mut Ui, sid: u64) {
        let shown = self
            .recover
            .get(&sid)
            .map(|r| (r.kind, r.confirm, r.rx.is_some()));
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("recuperar", sid)),
            shown.is_some(),
            MODAL_ANIM_S as f32,
        );
        let Some((kind, confirm, working)) = shown else {
            return;
        };
        let p = self.theme.palette;
        let title = "A sessão do Slim desta conversa precisa ser recuperada";
        let why = match kind {
            crate::slim::Recovery::Repair => {
                "O fim do arquivo da sessão ficou cortado (o app ou o Slim fecharam no meio de uma gravação). Recuperar tira o pedaço cortado e a conversa continua de onde parou."
            }
            crate::slim::Recovery::AbandonPending => {
                "A sessão tem trabalho que não terminou (uma ferramenta ou um pedido ao provedor em andamento quando o Slim parou). Para continuar, esse trabalho é abandonado sem repetir: o que ele já fez fica como está e não é desfeito. Confira o projeto antes de pedir de novo."
            }
        };
        announce(
            ui,
            Id::unique(("aviso-recuperar", sid)),
            &format!("{title}. {why}"),
        );
        let (mut go, mut abandon, mut later) = (false, false, false);
        let r = ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card(ui, &p, |ui| {
                notice_head(ui, &p, "alert", p.warning, title, None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, why);
                    ui.add_space(theme::SPACE_M);
                    ui.horizontal(|ui| {
                        if working {
                            ui.label(
                                RichText::new("Recuperando…")
                                    .size(theme::FS_SMALL)
                                    .color(p.text3),
                            );
                        } else if confirm {
                            // Este sim perde trabalho: o vermelho fica só aqui.
                            abandon =
                                Btn::new("Abandonar o trabalho pendente e recuperar", Kind::Danger)
                                    .show(ui, &p)
                                    .clicked();
                            later = Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked();
                        } else {
                            go = Btn::new("Recuperar", Kind::Primary).show(ui, &p).clicked();
                            later = Btn::new("Agora não", Kind::Secondary)
                                .show(ui, &p)
                                .clicked();
                        }
                    });
                });
            })
        });
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title));
        ui.add_space(theme::SPACE_M);
        if later {
            self.recover.remove(&sid);
        }
        match (go, abandon, kind) {
            // Trabalho pendente: o primeiro clique só pede a confirmação.
            (true, _, crate::slim::Recovery::AbandonPending) => {
                if let Some(r) = self.recover.get_mut(&sid) {
                    r.confirm = true;
                }
            }
            (true, _, crate::slim::Recovery::Repair) => self.start_recovery(sid, false),
            (_, true, _) => self.start_recovery(sid, true),
            _ => {}
        }
    }

    /// Roda o `--recover` fora da tela (lê e grava o arquivo da sessão); o fim chega em
    /// `poll_recovery`.
    pub(in crate::app) fn start_recovery(&mut self, sid: u64, abandon: bool) {
        let Some((id, cwd)) = self.slim_session(sid) else {
            self.recover.remove(&sid);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slim-desktop-recover".into())
            .spawn(move || {
                let _ = tx.send(crate::slim::recover_session(&cwd, &id, abandon));
                agent::wake();
            });
        match spawned {
            Ok(_) => {
                if let Some(r) = self.recover.get_mut(&sid) {
                    r.rx = Some(rx);
                }
            }
            Err(e) => self.push_status(sid, format!("Não consegui recuperar a sessão: {e}"), true),
        }
    }

    /// Recuperações que terminaram: a mensagem que não foi vai de novo.
    pub(in crate::app) fn poll_recovery(&mut self) {
        let done: Vec<(u64, Result<(), String>)> = self
            .recover
            .iter()
            .filter_map(|(sid, r)| match r.rx.as_ref()?.try_recv() {
                Ok(res) => Some((*sid, res)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some((*sid, Err("a recuperação parou sem responder".into())))
                }
            })
            .collect();
        for (sid, res) in done {
            let Some(r) = self.recover.remove(&sid) else {
                continue;
            };
            match res {
                Ok(()) => match r.resend {
                    Some(text) if !self.busy(sid) => {
                        self.push_status(
                            sid,
                            "Sessão recuperada; a mensagem foi de novo.".into(),
                            false,
                        );
                        self.start_run(sid, text);
                    }
                    _ => self.push_status(
                        sid,
                        "Sessão recuperada: a conversa pode continuar.".into(),
                        false,
                    ),
                },
                Err(e) => self.push_status(
                    sid,
                    format!("Não consegui recuperar a sessão: {}", agent::clip(&e, 600)),
                    true,
                ),
            }
        }
    }

    /// Comandos em segundo plano desta conversa (do agente ou `!&`): o motor dela fica vivo pelos
    /// que rodam e, quando terminam, o Slim continua sozinho. Lidos uma vez por quadro, para o
    /// chip e para a lista.
    pub(in crate::app) fn jobs_part(&self, sid: u64) -> Option<(TrayChip, JobsPart)> {
        let (id, cwd) = self
            .store
            .session(sid)
            .and_then(|s| Some((s.agent_session.clone()?, self.run_cwd(s)?)))?;
        let (running, done_all) = crate::slim::jobs_snapshot(&cwd, &id);
        let part = JobsPart {
            id,
            cwd,
            running,
            done_all,
        };
        let done = part.done(self.jobs_dismissed.get(&sid));
        let failed = done.iter().filter(|j| job_failed(j)).count();
        let chip = TrayChip::new(
            TrayPart::Jobs,
            "Comandos em segundo plano",
            ">_",
            "Ver os comandos. Quando terminarem, o Slim continua a conversa sozinho.",
        );
        let chip = match (part.running.as_slice(), done.len()) {
            ([], 0) => return None,
            // Um comando só: o próprio comando, sem um título repetindo o que ele já diz.
            ([j], 0) => TrayChip {
                text: j.command.lines().next().unwrap_or("").trim().to_owned(),
                meta: fmt_secs(j.elapsed_s),
                busy: true,
                ..chip
            },
            (running, done_n) => TrayChip {
                text: jobs_summary(running.len(), done_n, failed),
                busy: !running.is_empty(),
                failed: failed > 0,
                clear: running.is_empty().then_some("Limpar comandos terminados"),
                ..chip
            },
        };
        Some((chip, part))
    }

    /// A lista do chip dos comandos: uma linha por comando e, com algum rodando, os terminados
    /// recolhidos atrás de um rodapé.
    pub(in crate::app) fn jobs_body(&mut self, ui: &mut Ui, sid: u64, part: &JobsPart) {
        let p = self.theme.palette;
        let done = part.done(self.jobs_dismissed.get(&sid));
        let running = !part.running.is_empty();
        let show_done = !running || self.jobs_show_done.get(&sid).copied().unwrap_or(false);
        // (job, None: ver a saída; Some(true): Ctrl-C; Some(false): parar)
        let mut act: Option<(String, Option<bool>)> = None;
        let mut dismiss_one: Option<String> = None;
        let (mut toggle_done, mut dismiss_done) = (false, false);
        ui.spacing_mut().item_spacing.y = 0.0;
        for j in &part.running {
            job_row(ui, &p, j, &mut act, &mut dismiss_one);
        }
        if running && !done.is_empty() {
            let (fr, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), JOB_ROW_H), Sense::hover());
            let mut foot = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(fr)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            foot.add_space(DOCK_TEXT_X);
            let n = plural(done.len(), "concluído", "concluídos");
            let label = if show_done {
                format!("Ocultar {n}")
            } else {
                format!("+ {n}")
            };
            toggle_done = text_link(&mut foot, &label, theme::FS_CAPTION, &p).clicked();
            foot.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(theme::SPACE_M);
                dismiss_done = text_link(ui, "Limpar concluídos", theme::FS_CAPTION, &p).clicked();
            });
        }
        if show_done {
            for j in &done {
                job_row(ui, &p, j, &mut act, &mut dismiss_one);
            }
        }
        if toggle_done {
            self.jobs_show_done.insert(sid, !show_done);
        }
        if dismiss_done {
            self.dismiss_done_jobs(sid, part);
        } else if let Some(jid) = dismiss_one {
            self.jobs_dismissed.entry(sid).or_default().insert(jid);
        }
        if let Some((job, what)) = act {
            // A resposta (a saída ou a recusa do Slim) chega como aviso na conversa.
            let sent = match what {
                None => crate::slim::job_output(&part.cwd, &part.id, &job),
                // No modo da conversa: em Acesso total o motor parado passa para o automático antes.
                Some(interrupt) => crate::slim::job_control(
                    &part.cwd,
                    &part.id,
                    &job,
                    interrupt,
                    self.session_mode(sid),
                ),
            };
            if !sent {
                self.toast("O Slim desta conversa já fechou.");
            }
        }
    }

    /// Tira da bandeja todos os comandos que já terminaram.
    pub(in crate::app) fn dismiss_done_jobs(&mut self, sid: u64, part: &JobsPart) {
        self.jobs_dismissed
            .entry(sid)
            .or_default()
            .extend(part.done_all.iter().map(|j| j.id.clone()));
        self.jobs_show_done.remove(&sid);
    }

    /// Entrega a resposta ao agente e deixa na conversa o que foi decidido.
    pub(in crate::app) fn answer_ask(
        &mut self,
        sid: u64,
        ask: PendingAsk,
        reply: Reply,
        verb: &str,
    ) {
        let shown = match &reply {
            Reply::Choice(_, t) | Reply::Text(t) => {
                format!("{verb}: {}", t.lines().next().unwrap_or(""))
            }
            _ => format!("{verb}: {}", ask.text.lines().next().unwrap_or("")),
        };
        let sent = self.runs.get(&sid).is_some_and(|h| h.reply(&ask.id, reply));
        if sent {
            self.push_status(sid, shown, false);
        } else {
            self.toast("O agente já não está esperando esta resposta.");
        }
    }

    /// Pasta onde o Slim roda para a sessão: agente de swarm ou sessão isolada (worktree) roda na
    /// própria pasta; as demais, na do projeto.
    pub(in crate::app) fn run_cwd(&self, s: &store::Session) -> Option<PathBuf> {
        let project = self.store.project(s.project_id)?;
        Some(
            s.cwd
                .clone()
                .filter(|_| s.swarm.is_some() || s.work.is_some())
                .unwrap_or_else(|| project.path.clone()),
        )
    }

    /// Larga tudo o que roda para a sessão (ela vai sumir do app), inclusive o motor vivo dela
    /// (jobs em segundo plano, MCP).
    pub(in crate::app) fn drop_runs(&mut self, sid: u64) {
        self.stop(sid);
        self.runs.remove(&sid);
        if let Some((h, _)) = self.closing.remove(&sid) {
            h.stop();
        }
        self.waiting.remove(&sid);
        self.queued.remove(&sid);
        self.queue_held.remove(&sid);
        self.recover.remove(&sid);
        self.activity.remove(&sid);
        self.stopping.remove(&sid);
        self.paused.remove(&sid);
        self.watch.remove(&sid);
        self.asks.remove(&sid);
        self.live_tail.remove(&sid);
        self.always.retain(|(s, _)| *s != sid);
        self.drafts.remove(&Some(sid));
        self.handoffs.remove(&sid);
        self.mode_hints.remove(&sid);
        self.pending_mode_marker.remove(&sid);
        self.tray_open.remove(&sid);
        self.chat_pinned.remove(&sid);
        self.chat_scroll_prev.remove(&sid);
        self.jobs_dismissed.remove(&sid);
        self.jobs_show_done.remove(&sid);
        self.plan_visible_cache.remove(&sid);
        self.auto_open.retain(|(s, _)| *s != sid);
        self.auto_closed.retain(|(s, _)| *s != sid);
        self.user_toggled_work.retain(|(s, _)| *s != sid);
        self.tool_facts.retain(|(s, _), _| *s != sid);
        self.codemode_summaries.retain(|(s, _), _| *s != sid);
        self.work_group_cache.retain(|k, _| k.0 != sid);
        self.tcache.turn_layout.remove(&sid);
        self.subagent_ui.dismissed.remove(&sid);
        self.spend.borrow_mut().remove(&sid);
        if let Some(s) = self.store.session(sid)
            && let (Some(id), Some(cwd)) = (s.agent_session.clone(), self.run_cwd(s))
        {
            crate::slim::close_engine(&cwd, &id);
        }
    }

    /// Mensagem para a fila da sessão (vai quando o agente terminar). Textos comuns seguidos vão
    /// juntos, na ordem em que foram escritos; um comando vai sozinho.
    pub(in crate::app) fn enqueue(&mut self, sid: u64, text: String) {
        queue_push(self.queued.entry(sid).or_default(), text);
    }

    /// Mensagens que o Slim devolveu (escritas antes do que já estiver na fila): vão na frente.
    pub(in crate::app) fn queue_front(&mut self, sid: u64, texts: Vec<String>) {
        let old = self.queued.remove(&sid).unwrap_or_default();
        let mut q = Vec::new();
        for t in texts.into_iter().chain(old) {
            queue_push(&mut q, t);
        }
        if !q.is_empty() {
            self.queued.insert(sid, q);
        }
    }

    /// Manda a mensagem para o agente que está trabalhando, sem esperar ele acabar (ele lê na
    /// próxima pausa entre passos). Sem execução que aceite, vai para a fila. Um comando nunca
    /// vai como mensagem: roda já ou espera (ver `command_while_running`). `false`: o texto não
    /// saiu (fica no campo).
    pub(in crate::app) fn steer(&mut self, sid: u64, text: String) -> bool {
        if let Some(done) = self.command_while_running(sid, &text) {
            return done;
        }
        // Imagem ou `@arquivo` só vão no começo de uma resposta (no meio, o modelo receberia só o
        // caminho): a mensagem espera o agente terminar.
        if self.carries_attachments(sid, &text) {
            self.enqueue(sid, text);
            self.toast(ATTACHMENT_WAITS);
            return true;
        }
        match self.runs.get(&sid) {
            Some(h) if h.steer(text.clone()) => {}
            _ => self.enqueue(sid, text),
        }
        true
    }

    /// A mensagem leva imagem ou `@arquivo` do projeto, que o Slim só anexa no começo de uma
    /// resposta (lê o disco: confere se os arquivos existem).
    pub(in crate::app) fn carries_attachments(&self, sid: u64, text: &str) -> bool {
        self.store
            .session(sid)
            .and_then(|s| self.run_cwd(s))
            .is_some_and(|cwd| crate::slim::carries_attachments(&cwd, text))
    }

    /// Texto escrito com o agente trabalhando, como o terminal faz: `!& comando`, `/mcp`, `/jobs`,
    /// `/retry` e os outros comandos do Slim rodam já, e o `/compact` vai para o motor vivo (que
    /// resume na próxima pausa segura); um `!comando` espera o fim da execução (`Some(false)`: o
    /// texto fica no campo, com o aviso). `Some(true)`: atendido. `None`: não é comando (texto ou
    /// skill), segue para a fila ou para o agente.
    pub(in crate::app) fn command_while_running(&mut self, sid: u64, text: &str) -> Option<bool> {
        if let Some((background, _)) = bang_command(text) {
            if !background {
                self.toast("Comandos com ! rodam só sem execução ativa; aguarde ou pare o agente.");
                return Some(false);
            }
            self.send(sid, text.to_string());
            return Some(true);
        }
        if let Some(instructions) = compact_args(text) {
            let Some((id, cwd)) = self.slim_session(sid) else {
                self.toast("O /compact espera esta execução acabar: o Slim ainda não abriu a sessão desta conversa.");
                return Some(false);
            };
            if !crate::slim::compact_live(&cwd, &id, instructions.to_string()) {
                self.toast("O /compact espera esta execução acabar.");
                return Some(false);
            }
            self.push_command(sid, text.to_string());
            return Some(true);
        }
        if native_slash(text).is_some() {
            self.send(sid, text.to_string());
            return Some(true);
        }
        None
    }

    /// Execuções que um motor começou sozinho (um job em segundo plano terminou com a conversa
    /// parada): entram na conversa delas, se ela existe e está parada; senão seguem sem aparecer.
    pub(in crate::app) fn take_adopted(&mut self, now: f64) {
        for (cwd, id, h) in crate::slim::take_adopted() {
            let sid = self.session_of(&cwd, &id);
            match sid {
                Some(sid) if !self.busy(sid) && !self.closing.contains_key(&sid) => {
                    self.runs.insert(sid, h);
                    self.watch.insert(sid, Watch::new(now));
                    self.push_status(
                        sid,
                        "Um comando em segundo plano terminou; o Slim continuou.".into(),
                        false,
                    );
                }
                Some(_) => drop(h),
                // Nenhuma conversa é deste motor (ela foi apagada ou mudou de pasta): ele não segue
                // trabalhando sem ninguém ver.
                None => {
                    drop(h);
                    crate::slim::close_engine(&cwd, &id);
                }
            }
        }
    }

    /// A conversa da sessão `id` do Slim que roda na pasta `cwd`.
    pub(in crate::app) fn session_of(&self, cwd: &Path, id: &str) -> Option<u64> {
        self.store
            .sessions
            .iter()
            .find(|s| {
                s.agent_session.as_deref() == Some(id) && self.run_cwd(s).as_deref() == Some(cwd)
            })
            .map(|s| s.id)
    }

    /// O que os motores disseram fora de uma resposta (o MCP, a saída de um job, o login de um
    /// servidor MCP): entra na conversa de cada um.
    pub(in crate::app) fn take_notices(&mut self) {
        for (cwd, id, notice) in crate::slim::take_notices() {
            self.apply_notice(&cwd, &id, notice);
        }
    }

    pub(in crate::app) fn apply_notice(
        &mut self,
        cwd: &Path,
        id: &str,
        notice: crate::slim::Notice,
    ) {
        let Some(sid) = self.session_of(cwd, id) else {
            return;
        };
        match notice {
            crate::slim::Notice::Text { text, is_error } => {
                self.push_status(sid, agent::clip(&text, 2000), is_error)
            }
            crate::slim::Notice::JobOutput {
                id: job,
                command,
                text,
            } => {
                let t = store::now_ms();
                let command = if command.is_empty() {
                    job.clone()
                } else {
                    command
                };
                let input = serde_json::json!({ "command": command }).to_string();
                // O começo e o fim, como nas outras saídas: o que o comando escreveu por último é o fim.
                let output = if text.trim().is_empty() {
                    "(sem saída até agora)".to_string()
                } else {
                    crate::slim::clip_ends(&text, agent::MAX_TOOL_OUTPUT)
                };
                if let Some(s) = self.store.session_mut(sid) {
                    s.messages.push(Msg::Tool {
                        id: format!("saida-{job}-{t}"),
                        name: "shell".into(),
                        input,
                        output: Some(output),
                        is_error: false,
                        started_ms: t,
                        ended_ms: t,
                    });
                    s.touch(t);
                }
                self.mark_dirty();
            }
            crate::slim::Notice::McpLogin { name, url, opened } => {
                let opened = opened || open_url(&url);
                let text = if opened {
                    format!(
                        "Entre no servidor MCP {name} na página que abriu no navegador; a conversa segue quando o login terminar."
                    )
                } else {
                    format!("Para entrar no servidor MCP {name}, abra no navegador: {url}")
                };
                self.push_status(sid, text, false);
            }
        }
    }

    pub(in crate::app) fn push_status(&mut self, sid: u64, text: String, is_error: bool) {
        if let Some(s) = self.store.session_mut(sid) {
            s.messages.push(Msg::Status {
                text,
                is_error,
                at_ms: store::now_ms(),
            });
            s.touch(store::now_ms());
        }
        self.mark_dirty();
    }

    pub fn stop(&mut self, sid: u64) {
        if let Some(h) = self.runs.get(&sid) {
            h.stop();
            // Feedback imediato enquanto o motor encerra (pode levar até alguns segundos).
            self.stopping.insert(sid);
            self.activity.insert(sid, "Parando…".into());
            // Quem parou o agente não quer que ele volte sozinho: a fila (e o que o Slim devolver
            // dela) espera a pessoa mandar.
            self.queue_held.insert(sid);
            // Num agente de swarm: o turno parado por você não é reacordado na hora.
            if self.store.session(sid).is_some_and(|s| s.swarm.is_some()) {
                self.swarm.halted.insert(sid);
            }
            self.mark_dirty();
        }
        self.swarm.rings.remove(&sid);
    }

    /// Só para a foto de conferência: a sessão aberta com um agente calado há 42 s e o aviso aberto.
    #[cfg(unix)]
    /// Telas de conferência desta rodada: busca na conversa, busca da sidebar com filtro,
    /// pedido do agente e contexto quase cheio.
    pub fn demo_view(&mut self, view: &str) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        match view {
            "find" => {
                self.tcache.find = Some(Find {
                    query: "tema".into(),
                    current: 1,
                    total: 0,
                    focus: true,
                    scroll: true,
                })
            }
            "search" => {
                self.sidebar.open = true;
                self.sidebar.query = "escuro".into();
            }
            "search-filter" => {
                self.sidebar.open = true;
                self.sidebar.filter = Some(SearchFilter::Unread);
            }
            "ask" => {
                self.asks.insert(
                    sid,
                    PendingAsk {
                        id: "demo".into(),
                        kind: AskKind::Approval,
                        text: "Rodar `cargo test --release` na pasta do projeto".into(),
                        options: Vec::new(),
                        draft: String::new(),
                    },
                );
            }
            "question" => {
                let options = vec![
                    "Seguir o sistema\nMuda junto com o macOS".into(),
                    "Sempre escuro\nIgnora o sistema".into(),
                ];
                self.asks.insert(
                    sid,
                    PendingAsk {
                        id: "demo".into(),
                        kind: AskKind::Question,
                        text: "Qual deve ser o tema padrão?".into(),
                        options,
                        draft: String::new(),
                    },
                );
            }
            "context" => {
                if let Some(s) = self.store.session_mut(sid) {
                    s.context = (172_000, 200_000);
                }
            }
            // Comandos em segundo plano acima do campo: um só, ou vários com terminados.
            "jobs" | "jobs-many" => {
                let Some((cwd, agent_id)) = self.store.session(sid).and_then(|s| {
                    Some((
                        self.run_cwd(s)?,
                        s.agent_session.clone().unwrap_or_else(|| "demo".into()),
                    ))
                }) else {
                    return;
                };
                if let Some(s) = self.store.session_mut(sid) {
                    s.agent_session = Some(agent_id.clone());
                }
                let list: &[(&str, &str, u64, Option<i32>)] = if view == "jobs" {
                    &[("python3 << 'PYEOF'", "running", 75_000, None)]
                } else {
                    &[
                        ("cargo build --release", "running", 75_000, None),
                        ("npm run test -- --watch=false", "running", 12_000, None),
                        ("git fetch --all", "completed", 3_000, Some(0)),
                        ("pytest tests/api", "failed", 41_000, Some(2)),
                    ]
                };
                crate::slim::demo_jobs(&cwd, &agent_id, list);
            }
            // A aba Terminal do painel.
            "terminal" | "terminal-empty" => {
                self.store.settings.show_workspace = true;
                self.ws.project = self.store.session(sid).map(|s| s.project_id);
                self.ws.tab = Some(WsTab::Terminal);
            }
            // O agente trabalhando com um plano de cinco tarefas; "plan-open" com a lista aberta.
            #[cfg(unix)]
            "plan" | "plan-open" => {
                let Ok(h) = agent::spawn_silent(120) else {
                    return;
                };
                self.runs.insert(sid, h);
                if view == "plan-open" {
                    self.tray_open.insert(sid, Some(TrayPart::Plan));
                }
                let todos = r#"{"todos":[{"content":"Ler como o tema é aplicado","status":"completed"},{"content":"Guardar a escolha do tema nas preferências","status":"completed"},{"content":"Pôr o seletor de tema na tela de configurações, ao lado do tamanho da fonte","status":"in_progress"},{"content":"Seguir o sistema quando nada foi escolhido","status":"pending"},{"content":"Rodar os testes","status":"pending"}]}"#;
                if let Some(s) = self.store.session_mut(sid) {
                    let now = store::now_ms();
                    s.messages.push(Msg::User {
                        text: "Agora ponha o seletor na tela de configurações.".into(),
                        at_ms: now,
                        model: String::new(),
                    });
                    s.messages.push(Msg::Tool {
                        id: "plano".into(),
                        name: "TodoWrite".into(),
                        input: todos.into(),
                        output: Some("ok".into()),
                        is_error: false,
                        started_ms: now - 4_000,
                        ended_ms: now - 3_000,
                    });
                }
            }
            _ => {}
        }
    }

    pub fn demo_stall(&mut self) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let Ok(h) = agent::spawn_silent(120) else {
            return;
        };
        self.runs.insert(sid, h);
        let now = self.now_s();
        let mut w = Watch::new(now - 42.0);
        // Os subagentes da foto estão assim desde o começo: a marca deles não é avanço.
        w.observe(now - 42.0, self.subagent_pulse(sid).mark);
        let mut t = now - 41.0;
        while t <= now {
            w.tick(t, true);
            t += 1.0;
        }
        self.watch.insert(sid, w);
    }

    /// Aviso de agente parado (30 s sem nada, com você olhando), com Esperar e Parar.
    pub(in crate::app) fn stall_notice(&mut self, ui: &mut Ui, sid: u64) {
        let now = self.now_s();
        let stall = self
            .watch
            .get(&sid)
            .filter(|w| w.prompt_open())
            .map(|w| w.stall(now));
        // Chamado todo quadro (aberto ou não) para o aviso surgir suavemente quando abrir.
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("stall-notice", sid)),
            stall.is_some(),
            MODAL_ANIM_S as f32,
        );
        let Some(stall) = stall else { return };
        let p = self.theme.palette;
        self.drawn.stall_notice = true;
        // Texto fixo para o leitor de tela (o contador muda todo segundo e seria lido de novo).
        announce(
            ui,
            Id::unique(("aviso-parado", sid)),
            "O agente está sem mandar novidades. Dá para esperar ou parar.",
        );
        let mut wait = false;
        let mut stop = false;
        let (title, detail) = self.doing_now(sid).stall_copy(&fmt_secs(stall as u64));
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            notice_card_tinted(ui, &p, Some(p.warning), |ui| {
                notice_head(ui, &p, "alert", p.warning, &title, None);
                notice_body(ui, |ui| {
                    notice_detail(ui, &p, detail);
                    ui.add_space(theme::SPACE_M);
                    ui.horizontal(|ui| {
                        wait = Btn::new("Esperar", Kind::Secondary).show(ui, &p).clicked();
                        stop = Btn::new("Parar o agente", Kind::Secondary)
                            .show(ui, &p)
                            .clicked();
                    });
                });
            });
        });
        ui.add_space(theme::SPACE_M);
        if wait && let Some(w) = self.watch.get_mut(&sid) {
            w.defer(now);
        }
        if stop {
            self.stop(sid);
            if let Some(w) = self.watch.get_mut(&sid) {
                w.defer(now);
            }
        }
    }

    /// Progresso (0→1, com desaceleração) da entrada da tela aberta; pede quadros até terminar.
    pub(in crate::app) fn view_t(&self, ctx: &egui::Context) -> f32 {
        anim_progress(ctx, self.view_since, PAGE_ANIM_S)
    }

    /// Relógio do vigia, em segundos desde que o app abriu.
    pub(in crate::app) fn now_s(&self) -> f64 {
        self.clock0.elapsed().as_secs_f64()
    }

    /// O agente da sessão está só esperando subagentes: não tem o que terminar antes de ler uma
    /// mensagem, então o Enter manda já em vez de pôr na fila (o Slim larga a espera para
    /// responder e os subagentes seguem em segundo plano).
    pub(in crate::app) fn awaits_subagents(&self, sid: u64) -> bool {
        self.busy(sid) && matches!(self.doing_now(sid), Doing::Delegating { .. })
    }

    /// O que o agente da sessão está fazendo agora, pelo fim da conversa e pelos subagentes dela.
    pub(in crate::app) fn doing_now(&self, sid: u64) -> Doing {
        let msgs = self
            .store
            .session(sid)
            .map_or(&[][..], |s| s.messages.as_slice());
        Doing::of(
            msgs,
            self.activity.get(&sid).map(String::as_str),
            self.subagent_pulse(sid),
        )
    }

    /// Confere os vigias (no máximo uma vez por segundo cada). `focused`: a janela está na frente.
    pub(in crate::app) fn tick_watch(&mut self, focused: bool) -> bool {
        let now = self.now_s();
        let selected = self.store.selected_session;
        self.watch.retain(|sid, _| self.runs.contains_key(sid));
        // Quem espera subagentes está calado de propósito: o sinal de vida é o avanço deles.
        // Só olha quando a conferência de 1 s vence (lista vazia na maioria dos quadros).
        let delegating: Vec<(u64, bool, u64)> = self
            .watch
            .iter()
            .filter(|(_, w)| w.due(now))
            .filter_map(|(sid, _)| {
                let doing = self.doing_now(*sid);
                matches!(doing, Doing::Delegating { .. }).then(|| {
                    (
                        *sid,
                        doing.waits_on_person(),
                        self.subagent_pulse(*sid).mark,
                    )
                })
            })
            .collect();
        let mut changed = false;
        for (sid, w) in self.watch.iter_mut() {
            let delegated = delegating.iter().find(|d| d.0 == *sid);
            // Esperando a pessoa (um pedido, "Tentar de novo" com a conexão pausada, ou retomar
            // os subagentes pausados): o agente não está parado.
            if self.asks.contains_key(sid)
                || self.paused.contains_key(sid)
                || delegated.is_some_and(|d| d.1)
            {
                w.beat(now);
            } else if let Some(&(_, _, mark)) = delegated {
                w.observe(now, mark);
            }
            changed |= w.tick(now, focused && selected == Some(*sid));
        }
        changed
    }

    /// Recebe o que os agentes produziram desde o último quadro.
    pub fn pump(&mut self) {
        self.accounts.pump();
        for (ok, notice) in std::mem::take(&mut self.accounts.notices) {
            self.toast_with(
                notice,
                if ok { ToastIcon::Ok } else { ToastIcon::Info },
                None,
            );
        }
        let now = self.now_s();
        self.take_adopted(now);
        self.take_notices();
        let mut ids: Vec<u64> = self.runs.keys().copied().collect();
        for &sid in self.closing.keys() {
            if !self.runs.contains_key(&sid) {
                ids.push(sid);
            }
        }
        let mut events = Vec::new();
        // Turnos que acabaram agora (o swarm decide se o agente dorme ou é acordado de novo) e
        // ferramentas de swarm concluídas (lê o quadro na hora sem esperar o próximo tick).
        let mut ended = Vec::new();
        let mut title_candidates = Vec::new();
        let mut swarm_immediate = false;
        for sid in ids {
            events.clear();
            let open = self.runs.contains_key(&sid);
            let handle = self
                .runs
                .get(&sid)
                .or_else(|| self.closing.get(&sid).map(|(h, _)| h));
            if let Some(h) = handle {
                while let Ok(ev) = h.rx.try_recv() {
                    events.push(ev);
                }
            }
            // Quem já concluiu e demora a sair recebe o pedido de fim (uma vez).
            if let Some((h, since)) = self.closing.get_mut(&sid)
                && since.is_some_and(|at| at.elapsed() > CLOSING_GRACE)
            {
                h.stop();
                *since = None;
            }
            if events.is_empty() {
                continue;
            }
            if let Some(w) = self.watch.get_mut(&sid) {
                w.beat(now);
            }
            // O que passa (atividade, conexão pausada) fica fora da conversa e não precisa ser salvo.
            let mut paused_now = false;
            // O progresso do comando que roda ("shell: Compiling a") guarda as últimas linhas dele.
            // Só é lido quando chega atividade: sem ela, a conversa não é varrida à toa.
            let running_tool = events
                .iter()
                .any(|e| matches!(e, AgentEvent::Activity(_)))
                .then(|| self.store.session(sid))
                .flatten()
                .and_then(|s| {
                    s.messages.iter().rev().find_map(|m| match m {
                        Msg::Tool {
                            name, output: None, ..
                        } => Some(name.clone()),
                        _ => None,
                    })
                });
            let is_swarm_sess = self.store.session(sid).is_some_and(|s| s.swarm.is_some());
            events.retain(|e| match e {
                AgentEvent::Activity(a) => {
                    if let Some(line) = running_tool
                        .as_deref()
                        .and_then(|t| a.strip_prefix(t))
                        .and_then(|r| r.strip_prefix(": "))
                    {
                        push_tail(self.live_tail.entry(sid).or_default(), line);
                    }
                    if !self.stopping.contains(&sid) {
                        self.activity.insert(sid, a.clone());
                    }
                    false
                }
                AgentEvent::ToolStart { .. } | AgentEvent::ToolEnd { .. } => {
                    if is_swarm_sess {
                        swarm_immediate = true;
                    }
                    self.live_tail.remove(&sid);
                    true
                }
                AgentEvent::Done { .. } | AgentEvent::Exited { .. } => {
                    self.live_tail.remove(&sid);
                    true
                }
                AgentEvent::Paused(Some(why)) => {
                    self.paused.insert(sid, why.clone());
                    paused_now = true;
                    false
                }
                AgentEvent::Paused(None) => {
                    self.paused.remove(&sid);
                    false
                }
                _ => true,
            });
            // A conexão pausou e o Slim espera a pessoa ("Tentar de novo" ou "Parar"), como num
            // pedido: chama a atenção dela mesmo com a conversa em segundo plano.
            if paused_now && self.store.settings.notify_done {
                self.attention = true;
                let title = self
                    .store
                    .session(sid)
                    .map(|s| s.title.clone())
                    .unwrap_or_default();
                self.notices.push((
                    title,
                    "A conexão com o provedor pausou: tente de novo ou pare".to_string(),
                ));
            }
            // Só sinal de vida: nada muda na conversa nem precisa ser salvo.
            if events.iter().all(|e| matches!(e, AgentEvent::Beat)) {
                continue;
            }
            let kind = self
                .store
                .session(sid)
                .and_then(|s| self.store.project(s.project_id))
                .map(|p| p.agent);
            let selected = self.store.selected_session == Some(sid);
            let model = if events.iter().any(|e| matches!(e, AgentEvent::Steered(_))) {
                self.turn_model(sid)
            } else {
                String::new()
            };
            let mut exited = false;
            let Some(s) = self.store.session_mut(sid) else {
                self.runs.remove(&sid);
                self.stopping.remove(&sid);
                self.closing.remove(&sid);
                continue;
            };
            // A tela libera a sessão no "Concluído"; o motor desliga logo depois, sem segurar ninguém.
            let done = open && events.iter().any(|e| matches!(e, AgentEvent::Done { .. }));
            let mut asked = Vec::new();
            let mut requeued: Vec<String> = Vec::new();
            let mut recovery = None;
            let mut no_login = false;
            let mut ws_mutated = false;
            for ev in events.drain(..) {
                ws_mutated |= match &ev {
                    AgentEvent::ToolInput { .. } => true,
                    AgentEvent::ToolEnd {
                        id,
                        is_error: false,
                        ..
                    } => tool_may_mutate_workspace(&s.messages, id),
                    _ => false,
                };
                // O Slim abriu sem o login do provedor da conversa: o app confere de novo os logins
                // (o terminal pode ter trocado), para a próxima mensagem montar o pedido certo.
                no_login |= matches!(&ev, AgentEvent::Error(t) if t == crate::slim::NO_PROVIDER_PT);
                let ev = match ev {
                    // A sessão não retoma sem recuperação: o cartão oferece (o erro fica na conversa).
                    AgentEvent::NeedsRecovery(kind) => {
                        recovery = Some(kind);
                        continue;
                    }
                    AgentEvent::Ask {
                        id,
                        kind,
                        text,
                        options,
                    } => {
                        asked.push(PendingAsk {
                            id,
                            kind,
                            text,
                            options,
                            draft: String::new(),
                        });
                        continue;
                    }
                    // Mandada com o agente trabalhando e recebida pelo Slim: entra na conversa aqui.
                    AgentEvent::Steered(text) => {
                        s.messages.push(Msg::User {
                            text,
                            at_ms: store::now_ms(),
                            model: model.clone(),
                        });
                        continue;
                    }
                    // O Slim não entregou: sai da conversa (se tinha entrado) e volta para a fila.
                    AgentEvent::Requeue { text, shown } => {
                        if shown
                            && let Some(i) = s
                                .messages
                                .iter()
                                .rposition(|m| matches!(m, Msg::User { text: t, .. } if *t == text))
                        {
                            s.messages.remove(i);
                            if let Some(layout) = self.tcache.turn_layout.get_mut(&sid) {
                                layout.force_full = true;
                            }
                        }
                        requeued.push(text);
                        continue;
                    }
                    // Chegou conteúdo: ele mesmo diz o que o agente está fazendo.
                    ev @ (AgentEvent::ToolStart { .. }
                    | AgentEvent::TextDelta(_)
                    | AgentEvent::ThinkingDelta(_)
                    | AgentEvent::Thinking(_)
                    | AgentEvent::Text(_)) => {
                        self.activity.remove(&sid);
                        ev
                    }
                    ev => ev,
                };
                // Quem já concluiu não acrescenta nada ao sair: a conversa pode até já ter a
                // mensagem seguinte esperando por ele.
                if !open && matches!(ev, AgentEvent::Exited { .. }) {
                    exited = true;
                    continue;
                }
                let mutated_idx = apply_event(s, ev, kind, &mut exited);
                if let Some(idx) = mutated_idx
                    && let Some(layout) = self.tcache.turn_layout.get_mut(&sid)
                    && layout
                        .segs
                        .last()
                        .is_some_and(|last| idx < last.start as usize)
                {
                    layout.force_full = true;
                }
            }
            // Só o "há quanto tempo": o que o agente devolve não muda a ordem da lista.
            s.touch(store::now_ms());
            let title = s.title.clone();
            let sess_pid = s.project_id;
            if ws_mutated && self.ws.project == Some(sess_pid) {
                self.ws.tree.dir_cache.clear();
                self.ws.tree.all_files_stale = true;
                self.ws.changes.at = None;
                self.ws.preview.reload_at = None;
            }
            if !requeued.is_empty() {
                // Escritas antes do que já estiver na fila: vão na frente.
                self.queue_front(sid, requeued);
            }
            if no_login {
                self.accounts.refresh_status();
            }
            if let Some(kind) = recovery {
                // A mensagem que não foi volta depois da recuperação; um comando a pessoa repete.
                let resend = self
                    .store
                    .session(sid)
                    .and_then(|s| {
                        s.messages.iter().rev().find_map(|m| {
                            if let Msg::User { text, .. } = m {
                                Some(text.clone())
                            } else {
                                None
                            }
                        })
                    })
                    .filter(|t| !is_command(t));
                self.recover.insert(
                    sid,
                    Recover {
                        kind,
                        resend,
                        confirm: false,
                        rx: None,
                    },
                );
            }
            for a in asked {
                if a.kind == AskKind::Approval && self.always.contains(&(sid, a.text.clone())) {
                    self.answer_ask(sid, a, Reply::Approve, "Permitido (sempre nesta conversa)");
                } else {
                    if self.store.settings.notify_done {
                        self.attention = true;
                        self.notices
                            .push((title.clone(), "Esperando sua resposta".to_string()));
                    }
                    self.asks.insert(sid, a);
                }
            }
            let notify = self.store.settings.notify_done;
            let Some(s) = self.store.session_mut(sid) else {
                continue;
            };
            if open && (done || exited) {
                ended.push(sid);
                self.asks.remove(&sid);
                self.activity.remove(&sid);
                self.stopping.remove(&sid);
                self.paused.remove(&sid);
                if !selected {
                    s.unread = true;
                }
                let failed = (exited && !done)
                    || matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. }));
                if !failed && done {
                    title_candidates.push(sid);
                }
                if selected {
                    self.backdrop.beat(
                        if failed {
                            BackdropBeat::Fail
                        } else {
                            BackdropBeat::Done
                        },
                        [0.5, 0.5],
                    );
                }
                if notify {
                    self.attention = true;
                    self.notices.push((
                        s.title.clone(),
                        if failed {
                            "O agente parou com erro"
                        } else {
                            "O agente terminou"
                        }
                        .to_string(),
                    ));
                }
                self.watch.remove(&sid);
                // Concluiu e só falta o motor desligar (ele ainda guarda o arquivo da sessão).
                if let Some(h) = self.runs.remove(&sid)
                    && !exited
                {
                    self.closing.insert(sid, (h, Some(Instant::now())));
                }
            } else if exited {
                self.closing.remove(&sid);
            }
            self.save.dirty = true;
        }
        self.swarm_pump(&ended, swarm_immediate);
        for sid in title_candidates {
            self.maybe_request_title(sid);
        }
    }

    /// Mantém o zoom e o ajuste "Tamanho do texto" juntos: quem mudou por último manda.
    pub(in crate::app) fn sync_zoom(&mut self, ctx: &egui::Context) {
        let want = self.store.settings.text_scale.clamp(ZOOM_MIN, ZOOM_MAX);
        if (want - self.zoom_applied).abs() > 0.001 {
            ctx.set_zoom_factor(want);
            self.zoom_applied = want;
            return;
        }
        let now = ctx.zoom_factor();
        if (now - self.zoom_applied).abs() > 0.001 {
            let z = now.clamp(ZOOM_MIN, ZOOM_MAX);
            if (z - now).abs() > 0.001 {
                ctx.set_zoom_factor(z);
            }
            self.zoom_applied = z;
            self.store.settings.text_scale = z;
            self.mark_dirty();
        }
    }

    /// Texto para colar num pedido de ajuda: versão, sistema e o harness.
    /// Fica de fora tudo que é pessoal (conversas, contas, nomes de projeto).
    pub(in crate::app) fn support_info(&self) -> String {
        let mut out = format!(
            "Slim Desktop {}\nSistema: {} {}\nSlim: embutido\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        out.push_str(&format!(
            "Projetos: {}, sessões: {}\n",
            self.store.projects.len(),
            self.store.sessions.len()
        ));
        out
    }

    // ---------- frame ----------

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.sync_zoom(&ctx);
        let dark = match self.store.settings.theme {
            ThemePref::Light => false,
            ThemePref::Dark => true,
            ThemePref::System => ctx.system_theme().is_some_and(|t| t == egui::Theme::Dark),
        };
        let want = if dark { theme::DARK } else { theme::LIGHT };
        let now = ctx.input(|i| i.time);
        // "Reduzir animações" vale também para os desenhos que não enxergam o `App`.
        ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), self.store.settings.reduce_motion));
        theme::sync_animation_time(&ctx, self.store.settings.reduce_motion);
        // Troca de tema: as cores passam de uma paleta para a outra em 240 ms (na primeira
        // abertura, ou com animações reduzidas, troca direto).
        if self.theme.target != Some(want) {
            let first = self.theme.target.is_none();
            self.theme.target = Some(want);
            self.theme.fade =
                (!first && !self.store.settings.reduce_motion).then_some((self.theme.palette, now));
        }
        let pal = match self.theme.fade {
            Some((from, since)) if now - since < THEME_FADE_S => {
                ctx.request_repaint();
                let t = ((now - since) / THEME_FADE_S) as f32;
                let s = t * t * (3.0 - 2.0 * t);
                let a = if from.dark { 1.0 } else { 0.0 };
                let b = if want.dark { 1.0 } else { 0.0 };
                self.theme.dark_t = a + (b - a) * s;
                theme::mix(&from, &want, s)
            }
            _ => {
                self.theme.fade = None;
                self.theme.dark_t = if want.dark { 1.0 } else { 0.0 };
                want
            }
        };
        if pal != self.theme.palette || ctx.global_style().visuals.panel_fill != pal.page {
            self.theme.palette = pal;
            theme::apply(&ctx, &self.theme.palette);
        }
        let (focused, visible) = ctx.input(|i| {
            (
                i.raw.focused,
                i.viewport().minimized != Some(true) && i.viewport().occluded != Some(true),
            )
        });
        self.backdrop.set_window_state(focused, visible);
        self.backdrop.preview_active = false;
        if let Some(outcome) = self.backdrop.poll(&ctx, &mut self.store.settings.backdrop) {
            match outcome {
                Ok(msg) => {
                    self.mark_dirty();
                    self.toast_with(msg, ToastIcon::Ok, None);
                }
                Err(err) => self.toast_error(err),
            }
        }
        self.ensure_logos(&ctx);
        self.shortcuts(&ctx);
        self.handle_drops(&ctx);
        self.drawn = Drawn::default();

        let p = self.theme.palette;
        let key = Some(self.store.selected_session);
        let proj_key = self
            .store
            .selected_session
            .is_none()
            .then(|| self.selected_project_id())
            .flatten();
        if self.view_key != key || (self.store.selected_session.is_none() && self.view_project != proj_key) {
            self.swap_draft_for(
                self.view_key,
                self.view_project,
                self.store.selected_session,
                proj_key,
            );
            self.view_key = key;
            self.view_project = proj_key;
            self.view_since = ctx.input(|i| i.time);
        }
        titlebar_drag(ui);
        // A sidebar desliza ao esconder/mostrar (⌘B) e pode ser redimensionada com duplo clique para restaurar.
        let sb_want = !self.store.settings.sidebar_collapsed;
        let sb_open = ease_to(
            &ctx,
            Id::unique("sidebar-aberta"),
            if sb_want { 1.0 } else { 0.0 },
            theme::MOTION_PAGE,
        );
        self.slide_pending = 0.0;
        let sb_id = ui.scope_id().with("sidebar");
        let sb_rest_id = sb_id.with("descanso");
        if (sb_open == 0.0 || sb_open == 1.0)
            && let Some(rest) = ctx.data_mut(|d| d.remove_temp::<f32>(sb_rest_id))
            && let Some(mut st) = egui::PanelState::load(&ctx, sb_id)
        {
            st.outer_rect.set_width(rest);
            ctx.data_mut(|d| d.insert_persisted(sb_id, st));
        }
        // Recolhida, a sidebar deixa um trilho com os pontos dos projetos; ele some conforme ela abre.
        if sb_open < 1.0 {
            egui::Panel::left("trilho")
                .exact_size(RAIL_W * (1.0 - sb_open))
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(p.sidebar).inner_margin(Margin {
                    left: 0,
                    right: 0,
                    top: SIDEBAR_PAD_TOP,
                    bottom: 10,
                }))
                .show(ui, |ui| {
                    ui.multiply_opacity(1.0 - sb_open);
                    self.sidebar_rail(ui);
                });
        }
        if sb_open > 0.0 {
            let max_sb = (ui.available_width() - theme::CHAT_MIN)
                .clamp(theme::SIDEBAR_MIN, theme::SIDEBAR_MAX);
            let stored_sb = egui::PanelState::load(&ctx, sb_id).map(|s| s.size().x);
            let mut sb = egui::Panel::left("sidebar")
                .default_size(
                    self.store
                        .settings
                        .sidebar_width
                        .clamp(theme::SIDEBAR_MIN, max_sb),
                )
                .size_range(theme::SIDEBAR_MIN..=max_sb)
                .resizable(sb_open == 1.0)
                .show_separator_line(false);
            let rest_w = if sb_open < 1.0 {
                let rest = ctx.data_mut(|d| {
                    *d.get_temp_mut_or_insert_with(sb_rest_id, || {
                        stored_sb
                            .unwrap_or(self.store.settings.sidebar_width)
                            .clamp(theme::SIDEBAR_MIN, max_sb)
                    })
                });
                sb = sb.exact_size(rest * sb_open);
                // O que ainda falta a sidebar tomar da coluna: a largura dela menos o trilho que sai.
                self.slide_pending += (rest - RAIL_W) * (1.0 - sb_open);
                Some(rest)
            } else {
                None
            };
            let sb_reset_id = sb_id.with("reset");
            if sb_open == 1.0
                && ctx
                    .read_response(sb_id.with("__resize"))
                    .is_some_and(|h| h.double_clicked())
                && let Some(w) = stored_sb
            {
                ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(sb_reset_id));
                ease_to(&ctx, sb_reset_id, w, 0.0);
            }
            if ctx
                .data(|d| d.get_temp::<(f32, f32, f64)>(sb_reset_id))
                .is_some()
            {
                let target = theme::SIDEBAR_WIDTH.min(max_sb);
                let w = ease_to(&ctx, sb_reset_id, target, theme::MOTION_MOVE);
                let done = (w - target).abs() < 0.5;
                sb = sb.exact_size(if done { target } else { w });
                if done {
                    ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(sb_reset_id));
                }
            }
            let sb_resp = sb
                .frame(egui::Frame::new().fill(p.sidebar).inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: SIDEBAR_PAD_TOP,
                    bottom: 10,
                }))
                .show(ui, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    // Durante a animação de recolher/abrir, mantém a largura cheia deslizando para a esquerda sem esmagar textos.
                    let child_rect = match rest_w {
                        Some(rw) => {
                            let full = (rw - 20.0).max(160.0);
                            egui::Rect::from_min_size(
                                egui::pos2(rect.right() - full, rect.top()),
                                Vec2::new(full, rect.height()),
                            )
                        }
                        None => rect,
                    };
                    let mut inner = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(child_rect)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
                    inner.multiply_opacity(sb_open);
                    self.sidebar(&mut inner);
                    ui.advance_cursor_after_rect(rect);
                });
            if sb_open == 1.0 {
                let w = sb_resp.response.rect.width();
                if (w - self.store.settings.sidebar_width).abs() > 0.5
                    && !ctx.input(|i| i.pointer.any_down())
                {
                    self.store.settings.sidebar_width = w;
                    self.mark_dirty();
                }
                paint_splitter_pill(ui, &ctx, sb_id.with("__resize"), &p);
            }
        }

        let has_session = self
            .store
            .selected_session
            .and_then(|s| self.store.session(s))
            .is_some();
        // Subagentes começando na conversa aberta abrem o painel direito na aba deles.
        self.auto_open_subagents_panel();
        // O painel do swarm, quando aberto, fica no lugar do painel do projeto.
        let swarm_panel = self.swarm_panel_shown();
        let show_ws = (self.store.settings.show_workspace || swarm_panel) && has_session;
        // O painel (arquivos, mudanças, terminal ou o swarm) fica à direita da conversa, como a
        // sidebar à esquerda: a conversa é o centro. Ele abre e fecha deslizando a partir da borda
        // direita; ao fechar, mostra o que estava nele até sumir. Trocar projeto ↔ swarm esmaece
        // a entrada.
        let open = ease_to(
            &ctx,
            Id::unique("painel-aberto"),
            if show_ws { 1.0 } else { 0.0 },
            theme::MOTION_PAGE,
        );
        if show_ws && self.panel_swarm != swarm_panel {
            self.panel_swarm = swarm_panel;
            self.panel_since = ctx.input(|i| i.time);
        }
        // Durante o deslize a largura do painel é dada quadro a quadro (e o egui a grava); no
        // fim, aberto ou fechado, a de descanso volta.
        let panel_id = ui.scope_id().with("painel");
        let rest_id = panel_id.with("descanso");
        if (open == 0.0 || open == 1.0)
            && let Some(rest) = ctx.data_mut(|d| d.remove_temp::<f32>(rest_id))
            && let Some(mut st) = egui::PanelState::load(&ctx, panel_id)
        {
            st.outer_rect.set_width(rest);
            ctx.data_mut(|d| d.insert_persisted(panel_id, st));
        }
        if open > 0.0 && has_session {
            let stored = egui::PanelState::load(&ctx, panel_id).map(|s| s.size().x);
            // A conversa nunca fica mais estreita que CHAT_MIN.
            let max = (ui.available_width() - theme::CHAT_MIN).max(theme::PANEL_MIN);
            let default_w = self
                .store
                .settings
                .workspace_panel_width
                .unwrap_or(theme::PANEL_WIDTH)
                .clamp(theme::PANEL_MIN, max);
            let mut panel = egui::Panel::right("painel")
                .default_size(default_w)
                .size_range(theme::PANEL_MIN..=max)
                .resizable(true);
            // Largura de descanso enquanto desliza: o conteúdo é montado nela (só o corte muda), e não
            // na largura do momento, que faria abas, caminhos e nomes se recortarem a cada quadro.
            let mut slide_w = None;
            if open < 1.0 {
                let rest = ctx.data_mut(|d| {
                    *d.get_temp_mut_or_insert_with(rest_id, || stored.unwrap_or(default_w).min(max))
                });
                panel = panel.exact_size(rest * open);
                self.slide_pending += rest * (1.0 - open);
                slide_w = Some(rest);
            }
            // Duplo clique na divisória (que o egui já acende sob o mouse) volta à largura padrão,
            // deslizando.
            let reset_id = panel_id.with("reset");
            if open == 1.0
                && ctx
                    .read_response(panel_id.with("__resize"))
                    .is_some_and(|h| h.double_clicked())
                && let Some(w) = stored
            {
                ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(reset_id));
                ease_to(&ctx, reset_id, w, 0.0);
            }
            if ctx
                .data(|d| d.get_temp::<(f32, f32, f64)>(reset_id))
                .is_some()
            {
                let target = theme::PANEL_WIDTH.min(max);
                let w = ease_to(&ctx, reset_id, target, theme::MOTION_MOVE);
                let done = (w - target).abs() < 0.5;
                panel = panel.exact_size(if done { target } else { w });
                if done {
                    ctx.data_mut(|d| d.remove::<(f32, f32, f64)>(reset_id));
                    self.store.settings.workspace_panel_width = Some(target);
                    self.mark_dirty();
                }
            }
            // Um degrau abaixo da conversa, no tom da sidebar: as duas colunas de apoio leem
            // como uma camada só, e a linha divisória do painel separa.
            let fade = open * anim_progress(&ctx, self.panel_since, PAGE_ANIM_S);
            let panel_resp = panel
                .frame(egui::Frame::new().fill(p.sidebar))
                .show(ui, |ui| {
                    // O conteúdo desenha numa área do tamanho exato do painel, sem ocupar espaço no
                    // painel: uma aba mais larga (terminal, agentes do swarm) não o alarga sozinha.
                    let rect = ui.available_rect_before_wrap();
                    // Deslizando, a borda esquerda puxa o painel inteiro (como uma gaveta): o conteúdo fica
                    // preso a ela na largura cheia e o que ainda está fora da janela só é cortado.
                    let content = slide_w.map_or(rect, |w| {
                        egui::Rect::from_min_size(
                            rect.min,
                            Vec2::new(w.max(rect.width()), rect.height()),
                        )
                    });
                    let mut inner = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(content)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
                    inner.multiply_opacity(fade);
                    if self.panel_swarm {
                        self.swarm_panel(&mut inner)
                    } else {
                        self.workspace_panel(&mut inner)
                    }
                    ui.advance_cursor_after_rect(rect);
                });
            if open == 1.0
                && slide_w.is_none()
                && !ctx.input(|i| i.pointer.any_down())
                && ctx
                    .data(|d| d.get_temp::<(f32, f32, f64)>(reset_id))
                    .is_none()
            {
                let w = panel_resp.response.rect.width();
                if self
                    .store
                    .settings
                    .workspace_panel_width
                    .is_none_or(|prev| (prev - w).abs() > 0.5)
                {
                    self.store.settings.workspace_panel_width = Some(w);
                    self.mark_dirty();
                }
            }
            if open == 1.0 {
                paint_splitter_pill(ui, &ctx, panel_id.with("__resize"), &p);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.page))
            .show(ui, |ui| self.chat_column(ui));

        self.dialogs(&ctx);
        self.draw_toasts(&ctx);
        self.animate_popups(&ctx);

        // Aquece os 8 tamanhos principais no atlas de fontes, um por quadro após os dois quadros
        // iniciais de assentamento (e novamente se a escala da tela ou do texto mudar).
        let scale_bits = ctx.pixels_per_point().to_bits();
        if self.glyph_warm_scale != scale_bits {
            self.glyph_warm_scale = scale_bits;
            self.glyph_warm_step = Some(0);
            ctx.request_repaint();
        } else if let Some(step) = self.glyph_warm_step {
            if step == 0 {
                // Deixa o quadro seguinte assentar o scroll inicial antes de começar o aquecimento.
                self.glyph_warm_step = Some(1);
                ctx.request_repaint();
            } else if theme::warm_glyphs(&ctx, step - 1) {
                self.glyph_warm_step = Some(step + 1);
                ctx.request_repaint();
            } else {
                self.glyph_warm_step = None;
            }
        }

        // Só o terminal que está na tela acorda a tela quando o shell escreve.
        let term_shown = self.term.shown.take();
        for (pid, tabs) in &self.term.sessions {
            for t in tabs {
                t.set_visible(term_shown == Some((*pid, t.id)));
            }
        }

        // A tela mudou o que o `background` precisa acompanhar (um agente começou, um comando
        // foi rodado): ele roda de novo e pede a espera certa.
        if self.next_poll() != self.poll {
            ctx.request_repaint();
        }
        // O que a tela sujou agora (um ajuste, um rascunho) é salvo pelo `background`: ele volta
        // na hora de salvar mesmo que nenhum outro evento chegue.
        if self.save.dirty && !self.save.failed {
            ctx.request_repaint_after(SAVE_EVERY);
        }
    }

    /// Todo o trabalho que não desenha nada: eventos dos agentes, swarms, fila, vigia, avisos e
    /// salvamento. O eframe chama isto (`eframe::App::logic`) antes de cada `frame` e também com
    /// a janela coberta ou minimizada, quando o `frame` não roda. Não pode pintar nem usar `Ui`.
    pub fn background(&mut self, ctx: &egui::Context) {
        // Limpa antes de `pump()` para que qualquer evento que chegue durante ou após a
        // drenagem volte a acordar a tela.
        crate::agent::clear_wake();
        // Com a janela escondida só `raw.focused` e `viewport()` são atuais; o resto do input é
        // o do último quadro desenhado.
        let focused = ctx.input(|i| {
            i.raw.focused
                && i.viewport().minimized != Some(true)
                && i.viewport().occluded != Some(true)
        });
        self.finish_archiving(self.now_s());
        self.poll_recovery();
        self.poll_lanes();
        self.poll_assist();
        self.pump();
        self.poll_cache_keep_alive(ctx, focused);
        if std::mem::take(&mut self.attention) && !focused {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
            if let Some((title, body)) = notice_text(&self.notices) {
                notify_system(&title, &body);
            }
        }
        self.notices.clear();
        if self.tick_watch(focused) {
            ctx.request_repaint();
        }
        self.send_queued();
        self.sync_saved_queues();
        let awake_busy = !self.runs.is_empty()
            || !self.closing.is_empty()
            || !self.waiting.is_empty()
            || self.swarm_busy()
            || self.assist_busy()
            || crate::slim::running_jobs() > 0;
        let awake_grace =
            self.awake
                .update(self.store.settings.keep_awake, awake_busy, Instant::now());
        self.poll = self.next_poll();
        if let Some(wait) = self.poll {
            ctx.request_repaint_after(wait);
        }
        if let Some(wait) = awake_grace {
            ctx.request_repaint_after(wait);
        }
        self.check_saved();
        // Com resposta chegando a conversa muda o tempo todo: salva com menos frequência.
        let every = match () {
            _ if self.save.failed => SAVE_RETRY,
            _ if self.runs.is_empty() => SAVE_EVERY,
            _ => SAVE_EVERY_RUNNING,
        };
        if self.save.dirty && self.save.last_save.elapsed() > every {
            self.save_soon();
        } else if self.save.dirty {
            // Sem outro evento a caminho (janela escondida, agente quieto), volta só para salvar.
            // Depois de uma falha, tenta de novo com calma, para o aviso não se repetir sem parar.
            let wait = if self.save.failed { SAVE_RETRY } else { every };
            ctx.request_repaint_after(
                wait.saturating_sub(self.save.last_save.elapsed()) + Duration::from_millis(20),
            );
        }
    }

    /// De quanto em quanto tempo o `background` precisa rodar sem evento nenhum; `None` quando
    /// basta esperar alguém acordar a tela.
    pub(in crate::app) fn next_poll(&self) -> Option<Duration> {
        if self.accounts.busy() {
            // Login ou lista de modelos em andamento: os eventos do Slim chegam mesmo com as
            // Configurações fechadas.
            Some(Duration::from_millis(80))
        } else if self.swarm_busy() {
            // Um agente de swarm pode estar esperando a resposta do app a um pedido (criar
            // agente, estado): o quadro é conferido com mais frequência.
            Some(SWARM_POLL)
        } else if !self.runs.is_empty()
            || !self.closing.is_empty()
            || self.assist_busy()
            || self.lanes_busy()
        {
            // Agentes e comandos acordam a tela quando mandam algo (`agent::wake`); esta volta só
            // confere o vigia de agente parado, o relógio do comando e o fim de quem demora a sair.
            Some(Duration::from_secs(1))
        } else {
            // Todos os agentes de um swarm esperando sem o trabalho ter acabado: o app volta
            // para avisar o coordenador.
            self.swarm
                .quiet
                .map(|wait| wait.clamp(SWARM_POLL, Duration::from_secs(60)))
        }
    }

    /// Mensagens escritas enquanto o agente trabalhava seguem quando ele termina.
    pub(in crate::app) fn send_queued(&mut self) {
        let starting: Vec<u64> = self
            .waiting
            .keys()
            .copied()
            .filter(|s| !self.closing.contains_key(s))
            .collect();
        for sid in starting {
            if let Some(text) = self.waiting.remove(&sid) {
                self.start_run(sid, text);
            }
        }
        // Uma por vez (um comando não leva a mensagem seguinte junto); a fila de quem a pessoa
        // parou espera.
        let ready: Vec<u64> = self
            .queued
            .keys()
            .copied()
            .filter(|s| {
                !self.busy(*s) && !self.closing.contains_key(s) && !self.queue_held.contains(s)
            })
            .collect();
        for sid in ready {
            let Some(q) = self.queued.get_mut(&sid) else {
                continue;
            };
            let next = (!q.is_empty()).then(|| q.remove(0));
            if q.is_empty() {
                self.queued.remove(&sid);
            }
            if let Some(text) = next
                && self.store.session(sid).is_some()
            {
                self.send(sid, text);
            }
        }
        let rings: Vec<u64> = self
            .swarm
            .rings
            .keys()
            .copied()
            .filter(|s| !self.busy(*s))
            .collect();
        for sid in rings {
            if let Some(text) = self.swarm.rings.remove(&sid) {
                self.send_from_swarm(sid, text);
            }
        }
    }

    pub(in crate::app) fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dlg.dialog.is_some() {
            return;
        }
        let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        // ⌘↓ vai para o fim da conversa, mas só fora dos campos (neles, leva o cursor ao fim do texto).
        let typing = ctx.memory(|m| m.focused().is_some());
        let (to_end, find) = ctx.input_mut(|i| {
            (
                !typing && i.consume_key(egui::Modifiers::COMMAND, Key::ArrowDown),
                i.consume_key(egui::Modifiers::COMMAND, Key::F),
            )
        });
        // Consome ⌘⌥B antes de ⌘B para a sidebar esquerda não capturar o atalho do painel direito.
        let (ws_toggle, ws_find_files, ws_term, ws_tab_1, ws_tab_2, ws_tab_3, ws_tab_4, ws_tab_5) =
            ctx.input_mut(|i| {
                (
                    i.consume_key(cmd_alt, Key::B),
                    i.consume_key(cmd_shift, Key::O),
                    i.consume_key(egui::Modifiers::COMMAND, Key::J),
                    i.consume_key(cmd_shift, Key::Num1),
                    i.consume_key(cmd_shift, Key::Num2),
                    i.consume_key(cmd_shift, Key::Num3),
                    i.consume_key(cmd_shift, Key::Num4),
                    i.consume_key(cmd_shift, Key::Num5),
                )
            });
        let (b, n, k, p_cmd, comma, rename, pin, archive) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, Key::B),
                i.consume_key(egui::Modifiers::COMMAND, Key::N),
                i.consume_key(egui::Modifiers::COMMAND, Key::K),
                i.consume_key(egui::Modifiers::COMMAND, Key::P),
                i.consume_key(egui::Modifiers::COMMAND, Key::Comma),
                i.consume_key(egui::Modifiers::COMMAND, Key::R),
                i.consume_key(cmd_shift, Key::P),
                i.consume_key(cmd_shift, Key::A),
            )
        });
        if p_cmd {
            self.dlg.palette_nav = ListNav::default();
            self.dlg.dialog = Some(Dialog::CommandPalette {
                query: String::new(),
                focus: true,
            });
        }
        if comma {
            self.dlg.dialog = Some(Dialog::Settings);
        }
        // Atalhos da sessão aberta (os mesmos que aparecem nos menus dela).
        if let Some(sid) = self
            .store
            .selected_session
            .filter(|s| self.store.session(*s).is_some())
        {
            if find {
                // De novo com a busca aberta: só volta o foco para o campo dela.
                let query = self.tcache.find.take().map(|f| f.query).unwrap_or_default();
                self.tcache.find = Some(Find {
                    query,
                    current: 0,
                    total: 0,
                    focus: true,
                    scroll: true,
                });
            }
            if to_end {
                ctx.data_mut(|d| d.insert_temp(ids::jump_to_end(sid), true));
            }
            if rename {
                self.rename_session(sid);
            }
            if pin {
                self.toggle_pin(sid);
            }
            if archive {
                self.toggle_archive(sid);
            }
            if ws_toggle {
                if self.swarm_panel_shown() {
                    self.swarm.ui.open = false;
                    self.store.settings.show_workspace = false;
                } else {
                    self.store.settings.show_workspace = !self.store.settings.show_workspace;
                }
                self.mark_dirty();
            }
            if ws_find_files {
                self.swarm.ui.open = false;
                self.store.settings.show_workspace = true;
                self.ws.tab = Some(WsTab::Files);
                self.ws.tree.focus_filter = true;
                self.mark_dirty();
            }
            if ws_term {
                if self.store.settings.show_workspace
                    && !self.swarm_panel_shown()
                    && self.ws.tab == Some(WsTab::Terminal)
                {
                    self.store.settings.show_workspace = false;
                } else {
                    self.swarm.ui.open = false;
                    self.store.settings.show_workspace = true;
                    self.ws.tab = Some(WsTab::Terminal);
                    self.ws.focus_term = true;
                }
                self.mark_dirty();
            }
            let picked_tab = if ws_tab_1 {
                Some(WsTab::Files)
            } else if ws_tab_2 {
                Some(WsTab::Changes)
            } else if ws_tab_3 {
                Some(WsTab::Terminal)
            } else if ws_tab_4 {
                Some(WsTab::Subagents)
            } else if ws_tab_5 {
                Some(WsTab::Context)
            } else {
                None
            };
            if let Some(tab) = picked_tab {
                self.swarm.ui.open = false;
                self.store.settings.show_workspace = true;
                self.ws.tab = Some(tab);
                match tab {
                    WsTab::Changes => self.ws.changes.at = None,
                    WsTab::Terminal => self.ws.focus_term = true,
                    WsTab::Files | WsTab::Context | WsTab::Subagents => {}
                }
                self.mark_dirty();
            }
        }
        if b {
            self.store.settings.sidebar_collapsed = !self.store.settings.sidebar_collapsed;
            self.mark_dirty();
        }
        if n {
            match self.selected_project_id() {
                Some(pid) => self.new_session_in(pid),
                None => self.open_new_project(),
            }
        }
        if k {
            self.store.settings.sidebar_collapsed = false;
            self.sidebar.open = true;
            self.sidebar.focus = true;
        }
    }

    pub(in crate::app) fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        // Arquivos soltos com um projeto aberto viram anexos da próxima mensagem; uma pasta abre "Novo projeto".
        let mut files: Vec<PathBuf> = dropped.iter().filter(|p| p.is_file()).cloned().collect();
        // Imagem colada (⌘V com uma imagem copiada): vira um PNG temporário anexado.
        let pasted: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| {
                    if let egui::Event::PasteImage(img) = e {
                        Some(img.clone())
                    } else {
                        None
                    }
                })
                .collect()
        });
        for img in pasted {
            match save_pasted_image(&img) {
                Ok(path) => files.push(path),
                Err(e) => self.toast_error(format!("Não consegui anexar a imagem colada: {e}")),
            }
        }
        if !files.is_empty()
            && self.dlg.dialog.is_none()
            && let Some(pid) = self.selected_project_id()
        {
            self.attach_paths(pid, files);
        }
        if let Some(dir) = dropped.into_iter().find(|p| p.is_dir()) {
            // O nome fica vazio: o campo sugere o nome da pasta e ele vale se nada for digitado.
            self.dlg.dialog = Some(Dialog::NewProject {
                name: String::new(),
                path: dir.display().to_string(),
                agent: AgentKind::Slim,
                autonomy: self.store.settings.default_autonomy,
                error: String::new(),
            });
        }
    }

    // ---------- sidebar ----------
}

pub(in crate::app) fn is_readonly_tool_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "read"
            | "notebookread"
            | "list"
            | "ls"
            | "glob"
            | "grep"
            | "find"
            | "search"
            | "code_intel"
            | "webfetch"
            | "websearch"
            | "fetch"
            | "web_search"
            | "todowrite"
            | "todoread"
            | "update_plan"
            | "write_todos"
            | "todo_write"
    )
}

pub(in crate::app) fn tool_may_mutate_workspace(messages: &[Msg], call_id: &str) -> bool {
    let tool_name = messages.iter().rev().find_map(|m| match m {
        Msg::Tool {
            id, name, output, ..
        } if (!call_id.is_empty() && id == call_id) || (call_id.is_empty() && output.is_none()) => {
            Some(name.as_str())
        }
        _ => None,
    });
    match tool_name {
        Some(name) => !is_readonly_tool_name(name),
        // Sem correspondência prévia: preserva comportamento conservador para ferramentas desconhecidas.
        None => true,
    }
}

pub(in crate::app) fn apply_event(
    s: &mut store::Session,
    ev: AgentEvent,
    kind: Option<AgentKind>,
    finished: &mut bool,
) -> Option<usize> {
    let mut mutated_idx = None;
    match ev {
        AgentEvent::SessionId(id) => {
            s.agent_session = Some(id);
            s.agent_session_kind = kind;
        }
        AgentEvent::Text(t) => s.messages.push(Msg::Assistant { text: t }),
        AgentEvent::TextDelta(t) => match s.messages.last_mut() {
            Some(Msg::Assistant { text }) => text.push_str(&t),
            _ => s.messages.push(Msg::Assistant { text: t }),
        },
        AgentEvent::ThinkingDelta(t) => match s.messages.last_mut() {
            Some(Msg::Thinking { text, .. }) => text.push_str(&t),
            _ => s.messages.push(Msg::Thinking {
                text: t,
                at_ms: store::now_ms(),
            }),
        },
        AgentEvent::Thinking(t) => s.messages.push(Msg::Thinking {
            text: t,
            at_ms: store::now_ms(),
        }),
        // Pedidos à pessoa não viram mensagem: ficam num cartão até a resposta. Mensagens em
        // trânsito, atividade e pausa também são tratadas em `App::pump`.
        AgentEvent::Beat
        | AgentEvent::Ask { .. }
        | AgentEvent::Steered(_)
        | AgentEvent::Requeue { .. }
        | AgentEvent::Paused(_)
        | AgentEvent::Activity(_)
        | AgentEvent::NeedsRecovery(_) => {}
        AgentEvent::ToolStart { id, name, input } => {
            // A lista de tarefas restaurada volta igual no começo da conversa retomada: não repete.
            // (Só a lista de tarefas procura a anterior: os outros passos não varrem a conversa.)
            let last_todo = || {
                s.messages.iter().rev().find_map(|m| match m {
                    Msg::Tool {
                        name: n, input: i, ..
                    } if agent::is_todo_tool(n) => Some(i.as_str()),
                    _ => None,
                })
            };
            if agent::is_todo_tool(&name) && last_todo() == Some(input.as_str()) {
                return None;
            }
            s.messages.push(Msg::Tool {
                id,
                name,
                input,
                output: None,
                is_error: false,
                started_ms: store::now_ms(),
                ended_ms: 0,
            })
        }
        AgentEvent::ToolInput { id, input } => {
            if let Some(idx) = s
                .messages
                .iter()
                .rposition(|m| matches!(m, Msg::Tool { id: tid, .. } if *tid == id))
                && let Some(Msg::Tool { input: i, .. }) = s.messages.get_mut(idx)
            {
                *i = input;
                mutated_idx = Some(idx);
            }
        }
        AgentEvent::Context { used, window } => s.context = (used, window),
        AgentEvent::ToolEnd {
            id,
            output,
            is_error,
        } => {
            let open = s.messages.iter().rposition(|m| matches!(m, Msg::Tool { id: tid, output: None, .. } if *tid == id || id.is_empty()));
            // Um job em segundo plano que terminou publica a saída final no mesmo passo que o
            // lançou (como no terminal), no lugar do aviso de que ele começou.
            let launched = || {
                s.messages.iter().rposition(
                    |m| matches!(m, Msg::Tool { id: tid, .. } if !id.is_empty() && *tid == id),
                )
            };
            let slot = match open {
                Some(i) => Some(i),
                // Fim vazio de um passo que não apareceu (a lista repetida acima): nada a mostrar.
                None if output.is_empty() && !is_error => return None,
                None => launched(),
            };
            match slot.and_then(|i| s.messages.get_mut(i).map(|m| (i, m))) {
                Some((
                    idx,
                    Msg::Tool {
                        output: o,
                        is_error: e,
                        ended_ms,
                        ..
                    },
                )) => {
                    *o = Some(output);
                    *e = is_error;
                    *ended_ms = store::now_ms();
                    mutated_idx = Some(idx);
                }
                _ => {
                    let t = store::now_ms();
                    s.messages.push(Msg::Tool {
                        id,
                        name: "resultado".into(),
                        input: String::new(),
                        output: Some(output),
                        is_error,
                        started_ms: t,
                        ended_ms: t,
                    })
                }
            }
        }
        AgentEvent::Done { summary, is_error } => {
            let text = if summary.is_empty() {
                "Concluído".to_string()
            } else {
                format!("Concluído: {summary}")
            };
            s.messages.push(Msg::Status {
                text,
                is_error,
                at_ms: store::now_ms(),
            });
        }
        AgentEvent::Error(e) => s.messages.push(Msg::Status {
            text: e,
            is_error: true,
            at_ms: store::now_ms(),
        }),
        AgentEvent::Raw(r) => s.messages.push(Msg::Status {
            text: agent::clip(&r, 2000),
            is_error: false,
            at_ms: store::now_ms(),
        }),
        AgentEvent::Exited { code, stderr_tail } => {
            *finished = true;
            // Já concluiu, ou saiu sem erro logo depois de dizer o que deu errado: nada a acrescentar.
            let had_done = s
                .messages
                .iter()
                .rev()
                .take_while(|m| !matches!(m, Msg::User { .. }))
                .any(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")))
                || (code == Some(0)
                    && matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. })));
            for m in s
                .messages
                .iter_mut()
                .rev()
                .take_while(|m| !matches!(m, Msg::User { .. }))
            {
                if let Msg::Tool {
                    output: o @ None,
                    ended_ms,
                    ..
                } = m
                {
                    *o = Some(String::new());
                    *ended_ms = store::now_ms();
                }
            }
            if !had_done {
                let mut text = match code {
                    Some(0) => "O agente terminou.".to_string(),
                    Some(c) => format!("O agente parou com código {c}."),
                    None => "O agente foi interrompido.".to_string(),
                };
                if code != Some(0) && !stderr_tail.trim().is_empty() {
                    text.push('\n');
                    text.push_str(stderr_tail.trim());
                }
                s.messages.push(Msg::Status {
                    text,
                    is_error: code != Some(0),
                    at_ms: store::now_ms(),
                });
            }
        }
    }
    mutated_idx
}

// ---------- peças visuais ----------
