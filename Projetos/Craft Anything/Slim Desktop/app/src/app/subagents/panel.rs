use super::*;

pub(in crate::app) type SubagentArcSlice = (Instant, std::sync::Arc<[SubagentInfo]>);

impl App {
    /// Snapshot em tempo real dos subagentes avulsos pertencentes à sessão `sid`.
    pub(in crate::app) fn session_subagents(&self, sid: u64) -> Vec<SubagentInfo> {
        self.subagent_session_target(sid)
            .map(|(cwd, aid)| crate::slim::subagents_snapshot(&cwd, &aid))
            .unwrap_or_default()
    }

    /// Referência compartilhada (`O(1)`, sem clonar `SubagentInfo`) dos subagentes da sessão `sid`.
    pub(in crate::app) fn session_subagents_arc(
        &self,
        sid: u64,
    ) -> Option<(Instant, std::sync::Arc<[SubagentInfo]>)> {
        let (cwd, aid) = self.subagent_session_target(sid)?;
        crate::slim::subagents_arc(&cwd, &aid)
    }

    /// Limpa todo estado efêmero de UI dos subagentes da sessão `sid`.
    pub(in crate::app) fn clear_session_subagent_ui(&mut self, sid: u64) {
        self.subagent_ui.panel_opened.remove(&sid);
        self.subagent_ui.dismissed.remove(&sid);
        self.subagent_ui.live_md.retain(|(s, _), _| *s != sid);
        self.subagent_ui.drafts.retain(|(s, _), _| *s != sid);
        if self
            .subagent_ui
            .focus
            .as_ref()
            .is_some_and(|(s, _)| *s == sid)
        {
            self.subagent_ui.focus = None;
        }
        if self
            .subagent_ui
            .inline_steer_for
            .as_ref()
            .is_some_and(|(s, _)| *s == sid)
        {
            self.subagent_ui.inline_steer_for = None;
        }
        if self
            .subagent_ui
            .cancel_all_confirm
            .is_some_and(|(s, _)| s == sid)
        {
            self.subagent_ui.cancel_all_confirm = None;
        }
    }

    /// Lê os subagentes da sessão `sid` sem copiar a lista (`None`: não há nenhum).
    pub(in crate::app) fn with_session_subagents<R>(
        &self,
        sid: u64,
        read: impl FnOnce(&[SubagentInfo]) -> R,
    ) -> Option<R> {
        let (cwd, aid) = self.subagent_session_target(sid)?;
        crate::slim::with_live_subagents(&cwd, &aid, read)
    }

    /// Quantos subagentes da sessão trabalham ou estão pausados, e a marca de avanço deles.
    pub(in crate::app) fn subagent_pulse(&self, sid: u64) -> crate::slim::SubagentPulse {
        self.subagent_session_target(sid)
            .map(|(cwd, aid)| crate::slim::subagents_pulse(&cwd, &aid))
            .unwrap_or_default()
    }

    fn subagent_session_target(&self, sid: u64) -> Option<(PathBuf, String)> {
        let s = self.store.session(sid)?;
        Some((
            self.run_cwd(s)?,
            s.agent_session
                .clone()
                .unwrap_or_else(|| format!("__local_{sid}")),
        ))
    }

    fn session_parent_provider(&self, sid: u64) -> Option<String> {
        if let Some((cwd, aid)) = self.subagent_session_target(sid)
            && let Some(telemetry) = crate::slim::context_telemetry_snapshot(&cwd, &aid)
        {
            let live = telemetry.provider.trim();
            if !live.is_empty() {
                return Some(live.to_owned());
            }
        }
        if let Some(s) = self.store.session(sid)
            && let Some(proj) = self.store.project(s.project_id)
        {
            let p = proj.provider.trim();
            if !p.is_empty() {
                return Some(p.to_owned());
            }
        }
        self.accounts
            .active
            .map(|lp| crate::accounts::meta(lp).store_key.to_owned())
    }

    fn open_subagent_focus(&mut self, sid: u64, id: String) {
        self.subagent_ui.focus = Some((sid, id));
    }

    fn run_subagent_act(&self, cwd: &Path, agent_sid: &str, id: &str, act: SubAct) -> bool {
        match act {
            SubAct::Pause => crate::slim::subagent_pause(cwd, agent_sid, id),
            SubAct::Resume => crate::slim::subagent_resume(cwd, agent_sid, id),
            SubAct::Cancel => crate::slim::subagent_cancel(cwd, agent_sid, id),
        }
    }

    fn dispatch_subagent(
        &mut self,
        sid: u64,
        act: Option<(String, SubAct)>,
        msg: Option<(String, String, bool, Option<&'static str>)>,
        clear_inline: bool,
    ) {
        let Some((cwd, aid)) = self.subagent_session_target(sid) else {
            return;
        };
        let mut failed = act.is_some_and(|(id, a)| !self.run_subagent_act(&cwd, &aid, &id, a));
        if let Some((id, body, steer, toast_msg)) = msg {
            if crate::slim::subagent_message(&cwd, &aid, &id, body, steer) {
                self.subagent_ui.clear_draft(sid, &id);
                if clear_inline {
                    self.subagent_ui.inline_steer_for = None;
                }
                if let Some(m) = toast_msg {
                    self.toast(m);
                }
            } else {
                failed = true;
            }
        }
        if failed {
            self.toast(
                "Não consegui falar com o subagente: o motor desta conversa não está rodando.",
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_subagent_markdown(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        sub_id: &str,
        update_seq: u64,
        text: &str,
        live: bool,
        size: f32,
    ) {
        let p = self.theme.palette;
        let den = theme::chat_density(self.store.settings.compact_chat);
        let style = MdStyle::of(&den, size, den.line_height);
        if !live {
            markdown_lite_cached_styled(ui, text, &p, &mut self.tcache.md, style);
            return;
        }
        if self.subagent_ui.live_md.len() >= 16
            && !self
                .subagent_ui
                .live_md
                .contains_key(&(sid, sub_id.to_string()))
        {
            self.subagent_ui.live_md.retain(|(s, _), _| *s == sid);
            if self.subagent_ui.live_md.len() >= 16
                && let Some(evict) = self.subagent_ui.live_md.keys().next().cloned()
            {
                self.subagent_ui.live_md.remove(&evict);
            }
        }
        let state = self
            .subagent_ui
            .live_md
            .entry((sid, sub_id.to_string()))
            .or_default();
        // Fast path: se `update_seq` e `text.len()` não mudaram desde o último quadro, reutiliza
        // `stable_blocks` e `tail_blocks` sem re-hash O(N) nem re-parse de Markdown.
        let unchanged = update_seq != 0
            && state.last_seq == update_seq
            && state.last_len == text.len()
            && state.stable_bytes <= text.len();
        if !unchanged {
            let valid_prefix = text.len() >= state.last_len
                && state.stable_bytes <= text.len()
                && text.is_char_boundary(state.stable_bytes)
                && text_sig(&text[..state.stable_bytes]) == state.prefix_hash;
            if !valid_prefix {
                state.stable_bytes = 0;
                state.stable_blocks.clear();
                state.prefix_hash = text_sig("");
            }
            let tail = &text[state.stable_bytes..];
            let split = find_stable_md_split(tail);
            if split > 0 {
                state.stable_blocks.extend(md_blocks(&tail[..split]));
                state.stable_bytes += split;
                state.prefix_hash = text_sig(&text[..state.stable_bytes]);
            }
            state.tail_blocks = md_blocks(&text[state.stable_bytes..]);
            state.last_len = text.len();
            state.last_seq = update_seq;
        }
        if !state.stable_blocks.is_empty() {
            markdown_lite_blocks_styled(
                ui,
                &state.stable_blocks,
                &p,
                0,
                state.tail_blocks.first(),
                MdStyle {
                    partial: !state.tail_blocks.is_empty(),
                    ..style
                },
            );
        }
        if !state.tail_blocks.is_empty() {
            markdown_lite_blocks_styled(
                ui,
                &state.tail_blocks,
                &p,
                state.stable_blocks.len(),
                None,
                MdStyle {
                    streaming: true,
                    ..style
                },
            );
        }
    }

    fn paint_subagent_live_sections(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        id_salt: Id,
        sub: &SubagentInfo,
        elapsed_ms: u64,
        detail: bool,
    ) {
        let p = self.theme.palette;
        let reduce = self.store.settings.reduce_motion;
        if !sub.steps.is_empty() {
            if detail {
                let total = sub.total_steps.max(sub.steps.len());
                let head = if total > sub.steps.len() {
                    format!(
                        "Passos (mostrando últimos {} de {})",
                        sub.steps.len(),
                        total
                    )
                } else {
                    format!("Passos ({})", sub.steps.len())
                };
                lbl(ui, head, theme::FS_CAPTION, p.text3);
            }
            detail_slot(ui, detail, p.raised, p.border, |ui| {
                paint_subagent_steps_list(ui, id_salt.with("steps"), sub, elapsed_ms, &p, reduce);
            });
        }
        if sub.thinking || (!sub.live_thinking.trim().is_empty() && sub.result.is_none()) {
            paint_subagent_thinking(ui, id_salt.with("think"), sub, &p, reduce);
        }
        let has_running = sub.steps.iter().any(|s| s.running);
        let no_step_or_think = !has_running && !sub.thinking;
        if detail
            && sub.status.is_active()
            && (no_step_or_think || sub.pending_steers > 0 || sub.queued_messages > 0)
        {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if no_step_or_think {
                    status_icon_box(ui, 14.0, sub.status, &p, reduce);
                    paint_subagent_live_activity(ui, sub, p.text2, &p, reduce);
                }
                if sub.pending_steers > 0 {
                    let msg = plural(
                        sub.pending_steers,
                        "intervenção pendente",
                        "intervenções pendentes",
                    );
                    providers::pill(ui, &msg, p.accent, 1.0);
                }
                if sub.queued_messages > 0 {
                    providers::pill(
                        ui,
                        &format!("{} na fila", sub.queued_messages),
                        p.text2,
                        1.0,
                    );
                }
            });
        } else if !detail && sub.status.is_active() && no_step_or_think {
            paint_subagent_live_activity(ui, sub, p.text3, &p, reduce);
        }
        if let Some((text, live)) = subagent_body_text(sub) {
            if !detail {
                ui.separator();
            }
            let writing = live && sub.status == SubagentStatus::Running;
            detail_slot(ui, detail, p.raised, p.border, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if detail && writing {
                        status_icon_box(ui, 12.0, sub.status, &p, reduce);
                    }
                    let head = if writing {
                        "Escrevendo resposta…"
                    } else {
                        "Resposta"
                    };
                    lbl(ui, head, theme::FS_CAPTION, p.text3);
                });
                if detail {
                    ui.add_space(theme::SPACE_XS);
                }
                let fs = if detail {
                    theme::FS_READ
                } else {
                    theme::FS_SMALL
                };
                ui.scope_builder(egui::UiBuilder::new().id_salt(id_salt.with("md")), |ui| {
                    self.paint_subagent_markdown(ui, sid, &sub.id, sub.update_seq, text, live, fs);
                });
            });
        }
        if let Some(err) = &sub.error {
            let fill = p.raised.lerp_to_gamma(p.danger, 0.06);
            detail_slot(ui, detail, fill, p.danger.gamma_multiply(0.35), |ui| {
                wrap_label(ui, err, f_sm(), p.danger, true);
            });
        }
    }

    pub(in crate::app) fn dismiss_finished_subagents(&mut self, sid: u64) {
        let list = self.session_subagents(sid);
        if list.is_empty() {
            self.subagent_ui.dismissed.remove(&sid);
            return;
        }
        let set = self.subagent_ui.dismissed.entry(sid).or_default();
        set.extend(
            list.into_iter()
                .filter(|s| s.status.is_terminal())
                .map(|s| s.id),
        );
    }

    pub(in crate::app) fn subagents_tab(&mut self, ui: &mut Ui) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let p = self.theme.palette;
        let Some((captured_at, list)) = self.session_subagents_arc(sid) else {
            ui.add_space(theme::SPACE_S);
            lbl_w(
                ui,
                "Nenhum subagente nesta conversa. Eles aparecem aqui quando o agente divide o trabalho, ou com /subagents seguido da tarefa.",
                theme::FS_SMALL,
                p.text3,
            );
            return;
        };
        if list.iter().any(|s| s.status == SubagentStatus::Running) {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if list.is_empty() {
            ui.add_space(theme::SPACE_S);
            lbl_w(
                ui,
                "Nenhum subagente nesta conversa. Eles aparecem aqui quando o agente divide o trabalho, ou com /subagents seguido da tarefa.",
                theme::FS_SMALL,
                p.text3,
            );
            return;
        }
        let selected_sub = self
            .subagent_ui
            .focus
            .as_ref()
            .filter(|(s, _)| *s == sid)
            .map(|(_, id)| id.clone());
        let counts = group_counts(&list);
        let total_tokens: u64 = list
            .iter()
            .map(|s| s.input_tokens.saturating_add(s.output_tokens))
            .sum();
        let active_count = counts.running + counts.queued + counts.paused;
        let mut confirming_cancel = self
            .subagent_ui
            .cancel_all_confirm
            .filter(|&(s, t)| s == sid && t.elapsed() < providers::CONFIRM_FOR && active_count > 0)
            .is_some();
        if confirming_cancel {
            if self.dlg.dialog.is_none()
                && !ui.ctx().egui_wants_keyboard_input()
                && ui.input(|i| i.key_pressed(Key::Escape))
            {
                self.subagent_ui.cancel_all_confirm = None;
                confirming_cancel = false;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        } else {
            self.subagent_ui.cancel_all_confirm = None;
        }
        let mut batch_act: Option<SubAct> = None;
        let cancel_label = if confirming_cancel {
            format!("Cancelar {active_count}?")
        } else {
            "Cancelar todos".to_string()
        };
        let cancel_kind = if confirming_cancel {
            Kind::Danger
        } else {
            Kind::Quiet
        };
        let bulk: Vec<(&str, Kind, SubAct)> = [
            (
                "Pausar todos",
                Kind::Ghost,
                SubAct::Pause,
                counts.running + counts.queued > 0,
            ),
            (
                "Retomar todos",
                Kind::Ghost,
                SubAct::Resume,
                counts.paused > 0,
            ),
            (
                cancel_label.as_str(),
                cancel_kind,
                SubAct::Cancel,
                active_count > 0,
            ),
        ]
        .into_iter()
        .filter(|x| x.3)
        .map(|(l, k, a, _)| (l, k, a))
        .collect();
        let summary = if total_tokens > 0 {
            format!(
                "{} · {}",
                group_summary(&counts),
                crate::fmt::compact_tokens_short(total_tokens)
            )
        } else {
            group_summary(&counts)
        };
        let bulk_w: f32 = bulk
            .iter()
            .map(|&(l, k, _)| Btn::new(l, k).small().width(ui) + theme::SPACE_XS)
            .sum();
        let sum_w = plain_width(ui.painter(), &summary, f_cap());
        let same_row =
            SUB_TEXT_X + sum_w + 2.0 * ui.spacing().item_spacing.x + bulk_w <= ui.available_width();
        let mut bulk_row = |ui: &mut Ui| {
            rtl(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &(label, kind, act) in bulk.iter().rev() {
                    if btn_sm(ui, label, kind, &p).clicked() {
                        batch_act = Some(act);
                    }
                }
            });
        };
        ui.horizontal(|ui| {
            ui.add_space(SUB_TEXT_X);
            lbl_t(ui, &summary, theme::FS_CAPTION, p.text3);
            if same_row && !bulk.is_empty() {
                bulk_row(ui);
            }
        });
        if !same_row && !bulk.is_empty() {
            ui.horizontal(|ui| bulk_row(ui));
        }
        if list.len() > 1 && (active_count > 0 || counts.failed > 0) {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(SUB_TEXT_X);
                ui.spacing_mut().item_spacing.x = 4.0;
                for (f, label) in [
                    (SubagentFilter::All, "Todos"),
                    (SubagentFilter::Active, "Ativos"),
                    (SubagentFilter::Errors, "Erros"),
                ] {
                    let active = self.subagent_ui.filter == f;
                    let kind = if active { Kind::Secondary } else { Kind::Ghost };
                    if btn_sm(ui, label, kind, &p).clicked() {
                        self.subagent_ui.filter = f;
                    }
                }
            });
        } else {
            self.subagent_ui.filter = SubagentFilter::All;
        }
        ui.add_space(theme::SPACE_XS);
        // Ordena ativos acima dos finalizados preservando ordem de criação em cada grupo.
        let mut order: Vec<usize> = (0..list.len())
            .filter(|&idx| match self.subagent_ui.filter {
                SubagentFilter::All => true,
                SubagentFilter::Active => list[idx].status.is_active(),
                SubagentFilter::Errors => list[idx].status == SubagentStatus::Failed,
            })
            .collect();
        order.sort_by_key(|&idx| (!list[idx].status.is_active(), idx));
        let (mut open_id, mut action) = (None, None);
        let parent_provider = self.session_parent_provider(sid);
        ScrollArea::vertical()
            .id_salt(("subagents-tab", sid))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for idx in order {
                    let sub = &list[idx];
                    let elapsed = crate::slim::live_elapsed_ms(sub, captured_at);
                    let out = sub_row(
                        ui,
                        sid,
                        sub,
                        elapsed,
                        selected_sub.as_deref() == Some(sub.id.as_str()),
                        parent_provider.as_deref(),
                        &p,
                    );
                    if out.open {
                        open_id = Some(sub.id.clone());
                    }
                    if let Some(a) = out.act {
                        action = Some((sub.id.clone(), a));
                    }
                }
            });
        if let Some(sub_id) = open_id {
            self.open_subagent_focus(sid, sub_id);
        }
        if matches!(batch_act, Some(SubAct::Cancel)) && !confirming_cancel {
            self.subagent_ui.cancel_all_confirm = Some((sid, Instant::now()));
            batch_act = None;
        } else if batch_act.is_some() {
            self.subagent_ui.cancel_all_confirm = None;
        }
        if let Some(batch) = batch_act
            && let Some((cwd, aid)) = self.subagent_session_target(sid)
        {
            let mut any_sent = false;
            for sub in list.iter() {
                let want = match batch {
                    SubAct::Pause => {
                        matches!(sub.status, SubagentStatus::Running | SubagentStatus::Queued)
                    }
                    SubAct::Resume => sub.status == SubagentStatus::Paused,
                    SubAct::Cancel => sub.status.is_active(),
                };
                if want {
                    any_sent |= self.run_subagent_act(&cwd, &aid, &sub.id, batch);
                }
            }
            if !any_sent {
                self.toast("Não consegui falar com os subagentes: o motor desta conversa não está rodando.");
            }
        }
        if action.is_some() {
            self.dispatch_subagent(sid, action, None, false);
        }
    }

    pub(in crate::app) fn auto_open_subagents_panel(&mut self) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        if !self
            .with_session_subagents(sid, |list| list.iter().any(|s| s.status.is_active()))
            .unwrap_or(false)
        {
            self.subagent_ui.panel_opened.remove(&sid);
            return;
        }
        if !self.subagent_ui.panel_opened.insert(sid) || self.swarm_panel_shown() {
            return;
        }
        if !self.store.settings.show_workspace {
            if let Some(pid) = self.store.session(sid).map(|s| s.project_id) {
                self.switch_ws_project(pid);
            }
            self.store.settings.show_workspace = true;
            self.ws.tab = Some(WsTab::Subagents);
            self.mark_dirty();
        }
    }

    pub fn demo_subagents(&mut self, view: &str) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let Some(cwd) = self.store.session(sid).and_then(|s| self.run_cwd(s)) else {
            return;
        };
        const DEMO_ID: &str = "demo-subagentes";
        if let Some(s) = self.store.session_mut(sid) {
            s.agent_session = Some(DEMO_ID.into());
        }
        let step = |name: &str, target: &str, running: bool| crate::slim::SubagentStep {
            id: format!("{name}-{target}"),
            name: name.into(),
            target: target.into(),
            running,
            is_error: false,
            duration_ms: if running { 0 } else { 900 },
            preview: String::new(),
            started_elapsed_ms: 0,
        };
        let specs = [
            (
                "a",
                "Auditar autenticação",
                SubagentStatus::Running,
                "read · src/auth.rs",
                vec![
                    step("grep", "token", false),
                    step("read", "src/auth.rs", true),
                ],
                38u64,
                0usize,
            ),
            (
                "b",
                "Testes de integração",
                SubagentStatus::Running,
                "bash · cargo test",
                vec![step("bash", "cargo test --bin slim-desktop", true)],
                75,
                2,
            ),
            (
                "c",
                "Revisar cobrança",
                SubagentStatus::Paused,
                "Pausado",
                vec![step("read", "billing.rs", false)],
                21,
                0,
            ),
            (
                "d",
                "Mapear rotas da API",
                SubagentStatus::Completed,
                "Concluído",
                (0..9)
                    .map(|k| step("read", &format!("r{k}.rs"), false))
                    .collect(),
                42,
                0,
            ),
            (
                "e",
                "Lint do workspace",
                SubagentStatus::Failed,
                "Falhou",
                vec![step("bash", "cargo clippy", false)],
                0,
                0,
            ),
        ];
        let mut list: Vec<_> = specs
            .into_iter()
            .map(
                |(id, role, status, activity, steps, secs, queued_messages)| SubagentInfo {
                    id: id.into(),
                    role: role.into(),
                    prompt_summary: String::new(),
                    mode: slim_core::OperatingMode::Auto,
                    status,
                    activity: activity.into(),
                    steps,
                    live_text: String::new(),
                    thinking: false,
                    live_thinking: String::new(),
                    result: None,
                    error: None,
                    elapsed_ms: secs * 1000,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    provider: None,
                    model: None,
                    model_tier: Default::default(),
                    worktree_path: None,
                    pending_steers: 0,
                    queued_messages,
                    uncached_input_tokens: 0,
                    reasoning_tokens: 0,
                    turns_used: 0,
                    max_turns: 40,
                    total_steps: 0,
                    update_seq: 0,
                    tool_call_id: None,
                },
            )
            .collect();
        list[0].provider = Some("openai-codex".into());
        list[0].model = Some("gpt-5.6-sol".into());
        list[1].provider = Some("devin".into());
        list[1].model = Some("claude-sonnet-4-6".into());
        list[1].live_text = "### Resultado parcial\n\n- **H-014** (`drop_chunk`) confirmado como primitiva entre papéis\n- `freeze_chunk` bloqueado pela licença\n\nNenhum caminho novo além de `anon.set_shift`.".into();
        list[1].input_tokens = 18_400;
        list[2].provider = Some("anthropic".into());
        list[2].model = Some("claude-haiku-5-5".into());
        crate::slim::demo_live_subagents(&cwd, DEMO_ID, list);
        if view == "subagents-selected" {
            self.subagent_ui.focus = Some((sid, "b".into()));
        }
        if view == "subagents-waiting"
            && let Some(s) = self.store.session_mut(sid)
        {
            s.messages.push(Msg::Tool {
                id: "demo-espera".into(),
                name: "subagent".into(),
                input: r#"{"role":"Auditar autenticação"}"#.into(),
                output: None,
                is_error: false,
                started_ms: store::now_ms(),
                ended_ms: 0,
            });
        }
    }

    pub(in crate::app) fn subagents_part(
        &self,
        sid: u64,
        want_items: bool,
    ) -> Option<(TrayChip, Option<SubagentArcSlice>)> {
        let dismissed = self.subagent_ui.dismissed.get(&sid);
        let (captured_at, list) = self.session_subagents_arc(sid)?;
        let (mut total, mut running, mut paused, mut failed) = (0usize, 0usize, 0usize, 0usize);
        for s in list.iter() {
            if !s.status.is_active() && dismissed.is_some_and(|set| set.contains(&s.id)) {
                continue;
            }
            total += 1;
            match s.status {
                SubagentStatus::Running | SubagentStatus::Queued => running += 1,
                SubagentStatus::Paused => paused += 1,
                SubagentStatus::Failed => failed += 1,
                _ => {}
            }
        }
        if total == 0 {
            return None;
        }
        let ended = running + paused == 0;
        let chip = TrayChip {
            text: subagents_summary(running, paused, total, failed),
            busy: running > 0 && !self.store.settings.reduce_motion,
            failed: ended && failed > 0,
            clear: ended.then_some("Limpar subagentes concluídos"),
            ..TrayChip::new(
                TrayPart::Subagents,
                "Subagentes",
                "◇",
                "Acompanhar e controlar os subagentes",
            )
        };
        Some((chip, want_items.then_some((captured_at, list))))
    }

    pub(in crate::app) fn subagents_body(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        captured_at: Instant,
        all: &[SubagentInfo],
    ) {
        let p = self.theme.palette;
        let reduce = self.store.settings.reduce_motion;
        let dismissed = self.subagent_ui.dismissed.get(&sid);
        let visible_indices: Vec<usize> = all
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.status.is_active() || !dismissed.is_some_and(|set| set.contains(&s.id))
            })
            .map(|(i, _)| i)
            .collect();
        if visible_indices
            .iter()
            .any(|&i| all[i].status == SubagentStatus::Running)
        {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        const SUBAGENTS_DOCK_MAX_H: f32 = 196.0;
        let parent_provider = self.session_parent_provider(sid);
        let (mut open_detail, mut act, mut toggle_steer, mut send_inline) =
            (None, None, None, None);
        let est_h = visible_indices.len() as f32 * 31.0
            + if self
                .subagent_ui
                .inline_steer_for
                .as_ref()
                .is_some_and(|(s, _)| *s == sid)
            {
                44.0
            } else {
                0.0
            };
        let mut paint_rows = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for &idx in &visible_indices {
                let sub = &all[idx];
                let elapsed_ms = crate::slim::live_elapsed_ms(sub, captured_at);
                let (r, row_resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
                let hovered = ui.rect_contains_pointer(r);
                row_hover(ui, ui.painter(), r, &row_resp, theme::ROW_RADIUS, &p);
                let inline_open = self
                    .subagent_ui
                    .inline_steer_for
                    .as_ref()
                    .is_some_and(|(s, id)| *s == sid && id == &sub.id)
                    && sub.status.is_active();
                let right_edge = child_in(
                    ui,
                    r.shrink2(Vec2::new(4.0, 0.0)),
                    Layout::right_to_left(Align::Center),
                    |bar| {
                        bar.spacing_mut().item_spacing.x = 3.0;
                        let actions = hovered || inline_open;
                        if actions && sub.status.is_active() {
                            if let Some(a) = paint_subagent_controls(
                                bar,
                                sub.status,
                                &p,
                                Kind::Ghost,
                                Kind::Ghost,
                            ) {
                                act = Some((sub.id.clone(), a));
                            }
                            if btn_sm(bar, "Intervir", Kind::Ghost, &p)
                                .on_hover_text(
                                    "Enviar mensagem imediata (steer) ou na fila sem precisar pausar",
                                )
                                .clicked()
                            {
                                toggle_steer = Some(sub.id.clone());
                            }
                        }
                        if actions {
                            if btn_sm(bar, "Abrir", Kind::Ghost, &p)
                                .on_hover_text(
                                    "Ver atividade completa deste subagente em tempo real",
                                )
                                .clicked()
                            {
                                open_detail = Some(sub.id.clone());
                            }
                            bar.add_space(theme::SPACE_XS);
                        }
                        let steps = sub.total_steps.max(sub.steps.len());
                        let mut meta = format!("{}p · {}", steps, fmt_secs(elapsed_ms / 1000));
                        if let Some(model_lbl) =
                            subagent_model_label(sub, parent_provider.as_deref())
                        {
                            meta.push_str(" · ");
                            meta.push_str(&elide_chars(&model_lbl, 24));
                        }
                        bar.add(
                            Label::new(RichText::new(meta).size(theme::FS_CAPTION).color(p.text3))
                                .extend(),
                        )
                        .rect
                        .left()
                            - 8.0
                    },
                );
                paint_subagent_status_icon(
                    ui,
                    pos2(r.left() + DOCK_ICON_X, r.center().y),
                    sub.status,
                    &p,
                    reduce,
                );
                let left_x = r.left() + DOCK_TEXT_X;
                let avail = (right_edge - left_x).max(0.0);
                let role_c = if sub.status.is_active() {
                    p.ink
                } else {
                    p.text2
                };
                let role_r = paint_elided(
                    ui.painter(),
                    pos2(left_x, r.center().y),
                    &sub.role,
                    theme::medium(theme::FS_SMALL),
                    role_c,
                    (avail * 0.45).max(80.0).min(avail),
                );
                let act_x = role_r.right() + 8.0;
                let act_w = (right_edge - act_x).max(0.0);
                if act_w > 32.0 {
                    let is_err = sub.status == SubagentStatus::Failed
                        && sub.error.as_deref().is_some_and(|e| !e.trim().is_empty());
                    let base_act = if is_err {
                        sub.error
                            .as_deref()
                            .and_then(|e| e.lines().map(str::trim).find(|l| !l.is_empty()))
                            .unwrap_or("Falhou")
                            .to_string()
                    } else {
                        subagent_now_line(sub).unwrap_or_else(|| sub.activity.clone())
                    };
                    let act_txt = if sub.queued_messages > 0 {
                        format!("{base_act} · {} na fila", sub.queued_messages)
                    } else {
                        base_act
                    };
                    paint_elided(
                        ui.painter(),
                        pos2(act_x, r.center().y),
                        &act_txt,
                        f_cap(),
                        if is_err { p.danger } else { p.text3 },
                        act_w,
                    );
                }
                let title_hit =
                    Rect::from_min_max(r.min, pos2(right_edge.max(r.left()), r.bottom()));
                if hand(ui.interact(title_hit, row_resp.id.with("open-hit"), Sense::click()))
                    .clicked()
                {
                    open_detail = Some(sub.id.clone());
                }
                if inline_open {
                    let draft = self
                        .subagent_ui
                        .drafts
                        .entry((sid, sub.id.clone()))
                        .or_default();
                    send_inline = inline_steer_bar(
                        ui,
                        sid,
                        &sub.id,
                        draft,
                        &mut self.subagent_ui.inline_steer_for,
                        &p,
                    );
                }
            }
        };
        if est_h > SUBAGENTS_DOCK_MAX_H {
            let out = ScrollArea::vertical()
                .id_salt(("subagents-dock", sid))
                .min_scrolled_height(SUBAGENTS_DOCK_MAX_H)
                .max_height(SUBAGENTS_DOCK_MAX_H)
                .auto_shrink([false, false])
                .show(ui, |ui| paint_rows(ui));
            scroll_fades(ui, &out, p.surface);
        } else {
            paint_rows(ui);
        }
        if let Some(id) = open_detail {
            self.open_subagent_focus(sid, id);
        }
        if let Some(id) = toggle_steer {
            if self
                .subagent_ui
                .inline_steer_for
                .as_ref()
                .is_some_and(|(s, cur)| *s == sid && cur == &id)
            {
                self.subagent_ui.inline_steer_for = None;
            } else {
                self.subagent_ui.inline_steer_for = Some((sid, id));
            }
        }
        if act.is_some() || send_inline.is_some() {
            self.dispatch_subagent(sid, act, send_inline, true);
        }
    }

    pub(in crate::app) fn subagent_detail_view(&mut self, ui: &mut Ui, sid: u64) -> bool {
        let Some((focus_sid, sub_id)) = self.subagent_ui.focus.clone().filter(|(s, _)| *s == sid)
        else {
            return false;
        };
        let Some((captured_at, list)) = self.session_subagents_arc(focus_sid) else {
            self.subagent_ui.focus = None;
            return false;
        };
        let Some(sub) = list.iter().find(|s| s.id == sub_id) else {
            self.subagent_ui.focus = None;
            return false;
        };
        let elapsed_ms = crate::slim::live_elapsed_ms(sub, captured_at);
        if sub.status == SubagentStatus::Running {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        let p = self.theme.palette;
        let reduce = self.store.settings.reduce_motion;
        let parent_provider = self.session_parent_provider(sid);
        let parent_title = self
            .store
            .session(sid)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Conversa".into());
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending).max(280.0);
        let side = ((full - col) / 2.0).max(16.0);
        let (mut go_back, mut sub_act, mut copy_payload) =
            (false, None, None::<(&'static str, String)>);
        if self.dlg.dialog.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(Key::Escape))
        {
            go_back = true;
        }

        centered_col(ui, side, col, |ui| {
            ui.add_space(theme::SPACE_S);
            card(
                ui,
                p.raised,
                p.border,
                theme::CARD_RADIUS,
                Margin::symmetric(8, 6),
                |ui| {
                    ui.horizontal(|ui| {
                        rtl(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            sub_act = paint_subagent_controls(
                                ui,
                                sub.status,
                                &p,
                                Kind::Quiet,
                                Kind::Secondary,
                            );
                            let copy_text = sub
                                .result
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| {
                                    (!sub.live_text.trim().is_empty())
                                        .then_some(sub.live_text.as_str())
                                })
                                .or(sub.error.as_deref());
                            if let Some(txt) = copy_text
                                && btn_sm(ui, "Copiar", Kind::Ghost, &p)
                                    .on_hover_text("Copiar resposta ou erro do subagente")
                                    .clicked()
                            {
                                copy_payload = Some(("Conteúdo copiado.", txt.to_string()));
                            }
                            let tok = sub.input_tokens + sub.output_tokens;
                            let meta = if tok > 0 && col >= DETAIL_ROOMY_W {
                                let cache = subagent_cache_pct(sub)
                                    .map(|pct| format!(" · {pct}% cache"))
                                    .unwrap_or_default();
                                format!(
                                    "{} · {} tokens{cache}",
                                    fmt_secs(elapsed_ms / 1000),
                                    int_br(tok)
                                )
                            } else {
                                fmt_secs(elapsed_ms / 1000)
                            };
                            lbl(ui, meta, theme::FS_CAPTION, p.text3);
                            if col >= DETAIL_ROOMY_W {
                                let (sc, status_lbl) = subagent_status_style(sub.status, &p);
                                providers::pill(ui, status_lbl, sc, 1.0);
                            }
                            ltr(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let back = if col >= DETAIL_ROOMY_W {
                                    elide_chars(&parent_title, 26)
                                } else {
                                    "Voltar".into()
                                };
                                if btn_sm(ui, &format!("← {back}"), Kind::Ghost, &p)
                                    .on_hover_text("Voltar para a conversa principal (Esc)")
                                    .clicked()
                                {
                                    go_back = true;
                                }
                                status_icon_box(ui, 16.0, sub.status, &p, reduce);
                                ui.add(
                                    Label::new(
                                        RichText::new(&sub.role).font(theme::medium(theme::FS_UI)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&sub.role);
                            });
                        });
                    });
                    // Faixa secundária de telemetria: ID, modelo, modo, turnos, cache write e worktree.
                    let mut meta_bits = vec![sub.id.clone()];
                    if let Some(m) = sub.model.as_deref().filter(|m| !m.is_empty()) {
                        meta_bits.push(short_model_badge(m).to_string());
                    }
                    if sub.mode == slim_core::OperatingMode::ReadOnly {
                        meta_bits.push("Somente leitura".to_string());
                    }
                    if sub.turns_used > 0 {
                        if sub.max_turns > 0 && sub.max_turns < usize::MAX {
                            meta_bits.push(format!("{}/{} turnos", sub.turns_used, sub.max_turns));
                        } else {
                            meta_bits.push(plural(sub.turns_used, "turno", "turnos"));
                        }
                    }
                    if sub.cache_write_tokens > 0 {
                        meta_bits.push(format!(
                            "{} escrita cache",
                            crate::fmt::compact_tokens_short(sub.cache_write_tokens)
                        ));
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if subagent_is_cross_provider(sub, parent_provider.as_deref())
                            && let Some(prov) = sub.provider.as_deref().map(str::trim)
                        {
                            providers::pill(ui, subagent_provider_name(prov), p.accent, 1.0);
                        }
                        lbl(ui, meta_bits.join(" · "), theme::FS_CAPTION, p.text3);
                        if let Some(wt) = &sub.worktree_path
                            && btn_sm(ui, "Copiar worktree", Kind::Ghost, &p)
                                .on_hover_text(wt)
                                .clicked()
                        {
                            copy_payload = Some(("Caminho do worktree copiado.", wt.clone()));
                        }
                    });
                },
            );
        });

        let has_parent_notice = self.asks.contains_key(&sid)
            || self.paused.contains_key(&sid)
            || self.recover.contains_key(&sid)
            || self.watch.get(&sid).is_some_and(|w| w.prompt_open());
        if has_parent_notice {
            ui.add_space(theme::SPACE_S);
            centered_col(ui, side, col, |ui| {
                self.pause_card(ui, sid);
                self.ask_card(ui, sid);
                self.recover_card(ui, sid);
                self.stall_notice(ui, sid);
            });
        }

        ui.add_space(theme::SPACE_M);
        let body_h = (ui.available_height() - 112.0).max(120.0);
        ScrollArea::vertical()
            .id_salt(("subagent-detail", sid, &sub.id))
            .max_height(body_h)
            .auto_shrink([false, false])
            .stick_to_bottom(sub.status.is_active())
            .show(ui, |ui| {
                centered_col(ui, side, col, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    if !sub.prompt_summary.is_empty() {
                        paint_delegated_task_card(ui, &p, theme::CARD_PAD, &sub.prompt_summary);
                    }
                    self.paint_subagent_live_sections(
                        ui,
                        sid,
                        Id::unique(("sub-detail", sid, &sub.id)),
                        sub,
                        elapsed_ms,
                        true,
                    );
                    ui.add_space(theme::SPACE_L);
                });
            });

        let send_msg = self.subagent_detail_composer(ui, sid, sub, col, side);
        // Drena pedidos de abrir arquivo originados nos passos do detalhe (já que `composer.rs`
        // retorna cedo antes de `transcript()`).
        if let Some(file) = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<String>(file_request_id()))
        {
            self.open_project_file(ui.ctx(), sid, &file);
        }
        if let Some(cmd) = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<String>(terminal_request_id()))
        {
            self.take_to_terminal(cmd);
        }
        if let Some((notice, payload)) = copy_payload {
            ui.ctx().copy_text(payload);
            self.toast(notice);
        }
        if go_back {
            self.subagent_ui.focus = None;
        }
        let relaunching = sub.status.is_terminal();
        let msg = send_msg.map(|(m, steer)| {
            (
                sub.id.clone(),
                m,
                steer,
                Some(if relaunching {
                    "Subagente retomado com nova instrução."
                } else if steer {
                    "Instrução enviada ao subagente."
                } else {
                    "Instrução colocada na fila do subagente."
                }),
            )
        });
        if sub_act.is_some() || msg.is_some() {
            self.dispatch_subagent(sid, sub_act.map(|a| (sub.id.clone(), a)), msg, false);
        }
        true
    }

    fn subagent_detail_composer(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        sub: &SubagentInfo,
        col: f32,
        side: f32,
    ) -> Option<(String, bool)> {
        let p = self.theme.palette;
        let mut send_msg = None;
        ui.add_space(theme::SPACE_S);
        centered_col(ui, side, col, |ui| {
            let edit_id = Id::unique(("subagent-composer", sid, &sub.id));
            let focused = ui.memory(|m| m.has_focus(edit_id));
            let ime = ime_preedit_active(ui, edit_id, focused);
            let alt_enter =
                focused && !ime && consume_exact_key(ui, egui::Modifiers::ALT, Key::Enter);
            let plain_enter =
                focused && !ime && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter);
            let border = if focused { p.border_strong } else { p.border };
            card(
                ui,
                p.raised,
                border,
                theme::COMPOSER_RADIUS,
                Margin {
                    left: 12,
                    right: 8,
                    top: 8,
                    bottom: 8,
                },
                |ui| {
                    let paused = sub.status == SubagentStatus::Paused;
                    let terminal = sub.status.is_terminal();
                    let (hint, keys) = if terminal {
                        (
                            "Enviar instrução de continuação para este subagente…",
                            "Enter retoma o subagente com o histórico salvo",
                        )
                    } else if paused {
                        (
                            "Instrução para retomar o subagente…",
                            "Enter envia e retoma",
                        )
                    } else {
                        (
                            "Orientar o subagente…",
                            "Enter põe na fila · ⌥ Enter intervém agora",
                        )
                    };
                    let draft = self.subagent_ui.draft_mut(sid, &sub.id);
                    ui.add(
                        TextEdit::multiline(draft)
                            .id(edit_id)
                            .frame(egui::Frame::NONE)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .font(FontId::proportional(theme::FS_UI))
                            .hint_text(RichText::new(hint).color(p.text3)),
                    );
                    ui.add_space(theme::SPACE_S);
                    ui.horizontal(|ui| {
                        rtl(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let trimmed = draft.trim().to_string();
                            let ready = !trimmed.is_empty();
                            let steer_lbl = if terminal {
                                "Continuar"
                            } else if paused {
                                "Enviar e retomar"
                            } else {
                                "Intervir agora"
                            };
                            let enabled_btn = |ui: &mut Ui, label, kind| {
                                ui.add_enabled_ui(ready, |ui| btn_sm(ui, label, kind, &p).clicked())
                                    .inner
                            };
                            let steer_hit = enabled_btn(ui, steer_lbl, Kind::Primary);
                            if ready
                                && (steer_hit || alt_enter || ((paused || terminal) && plain_enter))
                            {
                                send_msg = Some((trimmed, true));
                            } else if !paused
                                && !terminal
                                && ready
                                && (enabled_btn(ui, "Na fila", Kind::Secondary) || plain_enter)
                            {
                                send_msg = Some((trimmed, false));
                            }
                            ltr(ui, |ui| lbl_t(ui, keys, theme::FS_CAPTION, p.text3));
                        });
                    });
                },
            );
        });
        send_msg
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn inline_subagent_step_body(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        id_salt: Id,
        live_sub: Option<&SubagentInfo>,
        captured_at: Option<Instant>,
        meta: Option<&SubagentToolMeta>,
        tool_name: &str,
        input: &str,
        output: Option<&str>,
        is_error: bool,
    ) {
        let p = self.theme.palette;
        if let Some(sub) = live_sub {
            let reduce = self.store.settings.reduce_motion;
            let parent_provider = self.session_parent_provider(sid);
            let elapsed_ms =
                captured_at.map_or(sub.elapsed_ms, |at| crate::slim::live_elapsed_ms(sub, at));
            if sub.status == SubagentStatus::Running {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            let (mut open_focus, mut act) = (false, None);
            card(
                ui,
                p.raised,
                p.border,
                theme::CARD_RADIUS,
                theme::CARD_PAD,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal(|ui| {
                        rtl(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if btn_sm(ui, "Abrir ao vivo ↗", Kind::Ghost, &p)
                                .on_hover_text("Abrir visão completa para acompanhar e orientar")
                                .clicked()
                            {
                                open_focus = true;
                            }
                            act = paint_subagent_controls(
                                ui,
                                sub.status,
                                &p,
                                Kind::Quiet,
                                Kind::Ghost,
                            );
                            ltr(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                status_icon_box(ui, 14.0, sub.status, &p, reduce);
                                let (sc, status_lbl) = subagent_status_style(sub.status, &p);
                                providers::pill(ui, status_lbl, sc, 1.0);
                                lbl_t(
                                    ui,
                                    subagent_row_meta_for(
                                        sub,
                                        elapsed_ms,
                                        parent_provider.as_deref(),
                                    ),
                                    theme::FS_CAPTION,
                                    p.text3,
                                );
                            });
                        });
                    });
                    self.paint_subagent_live_sections(ui, sid, id_salt, sub, elapsed_ms, false);
                },
            );
            if open_focus {
                self.open_subagent_focus(sid, sub.id.clone());
            }
            if let Some(a) = act {
                self.dispatch_subagent(sid, Some((sub.id.clone(), a)), None, false);
            }
            return;
        }
        if let Some(task) = meta.and_then(|m| m.prompt.as_deref()) {
            paint_delegated_task_card(ui, &p, Margin::symmetric(10, 6), &elide_chars(task, 320));
        } else if !tool_name.eq_ignore_ascii_case("subagent_control") {
            tool_input_view(ui, input, &p);
        }
        if let Some(o) = output.filter(|s| !s.trim().is_empty()) {
            ui.add_space(theme::SPACE_XS);
            let (meta_hdr, body) = split_subagent_output(o);
            let border = if is_error {
                p.danger.gamma_multiply(0.4)
            } else {
                p.border
            };
            card(
                ui,
                p.raised,
                border,
                theme::CARD_RADIUS,
                theme::CARD_PAD,
                |ui| {
                    if let Some(m) = meta_hdr {
                        lbl(ui, m, theme::FS_CAPTION, p.text3);
                        ui.add_space(theme::SPACE_XXS);
                    }
                    if is_error {
                        wrap_label(ui, body, f_sm(), p.danger, true);
                    } else {
                        ui.scope_builder(
                            egui::UiBuilder::new().id_salt(id_salt.with("out-md")),
                            |ui| {
                                self.paint_subagent_markdown(
                                    ui,
                                    sid,
                                    "",
                                    0,
                                    body,
                                    false,
                                    theme::FS_SMALL,
                                );
                            },
                        );
                    }
                },
            );
        }
    }
}

fn inline_steer_bar(
    ui: &mut Ui,
    sid: u64,
    sub_id: &str,
    draft: &mut String,
    inline_for: &mut Option<(u64, String)>,
    p: &Palette,
) -> Option<(String, String, bool, Option<&'static str>)> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.add_space(DOCK_TEXT_X);
        let field_id = Id::unique(("sub-inline-steer", sid, sub_id));
        let w = (ui.available_width() - 180.0).max(140.0);
        let resp = egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border_strong))
            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
            .inner_margin(Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.add(
                    TextEdit::singleline(draft)
                        .id(field_id)
                        .frame(egui::Frame::NONE)
                        .desired_width(w)
                        .font(f_sm())
                        .hint_text(
                            RichText::new("Orientar subagente… (Enter intervém agora)")
                                .font(f_sm())
                                .color(p.text3),
                        ),
                )
            })
            .inner;
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let trimmed = draft.trim().to_string();
        if !trimmed.is_empty() {
            if enter
                || btn_sm(ui, "Agora", Kind::Secondary, p)
                    .on_hover_text("Intervenção imediata (steer); retoma se pausado")
                    .clicked()
            {
                out = Some((sub_id.to_owned(), trimmed.clone(), true, None));
            }
            if btn_sm(ui, "Na fila", Kind::Ghost, p)
                .on_hover_text("Executa logo após a etapa atual deste subagente")
                .clicked()
            {
                out = Some((sub_id.to_owned(), trimmed, false, None));
            }
        }
        if icon_button(ui, "✕", "Fechar", p).clicked() {
            *inline_for = None;
        }
    });
    out
}

fn status_icon_box(ui: &mut Ui, sz: f32, status: SubagentStatus, p: &Palette, reduce: bool) {
    let (ir, _) = ui.allocate_exact_size(Vec2::splat(sz), Sense::hover());
    paint_subagent_status_icon(ui, ir.center(), status, p, reduce);
}

fn centered_col(ui: &mut Ui, side: f32, col: f32, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.set_width(col);
            add(ui);
        });
    });
}

fn detail_slot(
    ui: &mut Ui,
    in_card: bool,
    fill: Color32,
    border: Color32,
    add: impl FnOnce(&mut Ui),
) {
    if in_card {
        card(ui, fill, border, theme::CARD_RADIUS, theme::CARD_PAD, add);
    } else {
        add(ui);
    }
}

fn subagent_body_text(sub: &SubagentInfo) -> Option<(&str, bool)> {
    sub.result
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| (s, false))
        .or_else(|| (!sub.live_text.trim().is_empty()).then_some((sub.live_text.as_str(), true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subagent_detail_view_drains_terminal_request_id_on_same_frame() {
        let dir = crate::util::TestDir::new("subagents-detail-term-req");
        let mut st = Store::default();
        let pid = st.add_project(
            "p",
            dir.path().to_path_buf(),
            AgentKind::Slim,
            Autonomy::Edit,
        );
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        app.store.session_mut(sid).unwrap().agent_session = Some("detail-term-test".into());
        let sub = SubagentInfo {
            id: "sa-term".into(),
            role: "Runner".into(),
            prompt_summary: String::new(),
            mode: slim_core::OperatingMode::Auto,
            status: SubagentStatus::Running,
            activity: String::new(),
            steps: Vec::new(),
            live_text: String::new(),
            thinking: false,
            live_thinking: String::new(),
            result: None,
            error: None,
            elapsed_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            provider: None,
            model: None,
            model_tier: Default::default(),
            worktree_path: None,
            pending_steers: 0,
            queued_messages: 0,
            uncached_input_tokens: 0,
            reasoning_tokens: 0,
            turns_used: 0,
            max_turns: 40,
            total_steps: 0,
            update_seq: 0,
            tool_call_id: None,
        };
        crate::slim::demo_live_subagents(dir.path(), "detail-term-test", vec![sub]);
        app.subagent_ui.focus = Some((sid, "sa-term".into()));

        let ctx = crate::app::tests::headless();
        set_temp(&ctx, terminal_request_id(), "echo ok".to_string());
        let _ = crate::app::tests::run_frame(&ctx, 0.05, |ui| {
            assert!(app.subagent_detail_view(ui, sid));
        });
        assert!(
            ctx.data_mut(|d| d.remove_temp::<String>(terminal_request_id()))
                .is_none(),
            "subagent_detail_view must drain terminal_request_id()"
        );
        assert_eq!(app.ws.tab, Some(WsTab::Terminal));

        app.term.sessions.clear();
        crate::slim::demo_live_subagents(dir.path(), "detail-term-test", Vec::new());
    }
}
