use super::*;

impl App {
    /// Snapshot em tempo real dos subagentes avulsos pertencentes à sessão `sid`.
    pub(in crate::app) fn session_subagents(&self, sid: u64) -> Vec<SubagentInfo> {
        let Some(s) = self.store.session(sid) else {
            return Vec::new();
        };
        let Some(cwd) = self.run_cwd(s) else {
            return Vec::new();
        };
        let agent_sid = s.agent_session.as_deref().unwrap_or("");
        crate::slim::subagents_snapshot(&cwd, agent_sid)
    }

    /// Lê os subagentes da sessão `sid` sem copiar a lista (`None`: não há nenhum).
    pub(in crate::app) fn with_session_subagents<R>(
        &self,
        sid: u64,
        read: impl FnOnce(&[SubagentInfo]) -> R,
    ) -> Option<R> {
        let (cwd, agent_sid) = self.subagent_session_target(sid)?;
        crate::slim::with_live_subagents(&cwd, &agent_sid, read)
    }

    /// Quantos subagentes da sessão trabalham ou estão pausados, e a marca de avanço deles.
    pub(in crate::app) fn subagent_pulse(&self, sid: u64) -> crate::slim::SubagentPulse {
        self.subagent_session_target(sid)
            .map(|(cwd, agent_sid)| crate::slim::subagents_pulse(&cwd, &agent_sid))
            .unwrap_or_default()
    }

    fn subagent_session_target(&self, sid: u64) -> Option<(PathBuf, String)> {
        let s = self.store.session(sid)?;
        let cwd = self.run_cwd(s)?;
        Some((cwd, s.agent_session.clone().unwrap_or_default()))
    }

    /// Dispensa subagentes já finalizados da faixa acima do composer ao iniciar um novo turno.
    pub(in crate::app) fn dismiss_finished_subagents(&mut self, sid: u64) {
        let list = self.session_subagents(sid);
        if list.is_empty() {
            // Motor novo recomeça em `sub-1`: os dispensados do anterior não valem para ele.
            self.subagent_ui.dismissed.remove(&sid);
            return;
        }
        let set = self.subagent_ui.dismissed.entry(sid).or_default();
        for s in list {
            if s.status.is_terminal() {
                set.insert(s.id);
            }
        }
    }

    /// Aba "Subagentes" do painel direito: os subagentes da conversa aberta, um por linha, com o
    /// que cada um faz agora, ações rápidas no hover e clique para acompanhar na área principal.
    pub(in crate::app) fn subagents_tab(&mut self, ui: &mut Ui) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let list = self.session_subagents(sid);
        let p = self.theme.palette;
        if list.is_empty() {
            ui.add_space(theme::SPACE_S);
            ui.add(
                egui::Label::new(
                    RichText::new("Nenhum subagente nesta conversa. Eles aparecem aqui quando o agente divide o trabalho, ou com /subagents seguido da tarefa.")
                        .size(theme::FS_SMALL)
                        .color(p.text3),
                )
                .wrap(),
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
        let mut batch_act: Option<SubAct> = None;
        // As ações em lote, da esquerda para a direita; cada uma só aparece quando tem em quem agir.
        let mut bulk: Vec<(&str, Kind, SubAct)> = Vec::new();
        if counts.running + counts.queued > 0 {
            bulk.push(("Pausar todos", Kind::Ghost, SubAct::Pause));
        }
        if counts.paused > 0 {
            bulk.push(("Retomar todos", Kind::Ghost, SubAct::Resume));
        }
        if counts.running + counts.queued + counts.paused > 0 {
            bulk.push(("Cancelar todos", Kind::Danger, SubAct::Cancel));
        }
        let summary = group_summary(&counts);
        let caption_w = |ui: &Ui, text: &str| {
            ui.painter()
                .layout_no_wrap(
                    text.to_owned(),
                    FontId::proportional(theme::FS_CAPTION),
                    Color32::PLACEHOLDER,
                )
                .size()
                .x
        };
        let bulk_w: f32 = bulk
            .iter()
            .map(|&(label, kind, _)| Btn::new(label, kind).small().width(ui, &p) + theme::SPACE_XS)
            .sum();
        // Resumo e ações dividem a linha só quando cabem; senão as ações descem, em vez de cobrir o resumo.
        let same_row =
            SUB_TEXT_X + caption_w(ui, &summary) + 2.0 * ui.spacing().item_spacing.x + bulk_w
                <= ui.available_width();
        let mut bulk_row = |ui: &mut Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &(label, kind, act) in bulk.iter().rev() {
                    if Btn::new(label, kind).small().show(ui, &p).clicked() {
                        batch_act = Some(act);
                    }
                }
            });
        };
        // O resumo começa na coluna do texto das linhas, não na borda do painel.
        ui.horizontal(|ui| {
            ui.add_space(SUB_TEXT_X);
            ui.add(
                egui::Label::new(
                    RichText::new(summary)
                        .size(theme::FS_CAPTION)
                        .color(p.text3),
                )
                .truncate(),
            );
            if same_row && !bulk.is_empty() {
                bulk_row(ui);
            }
        });
        if !same_row && !bulk.is_empty() {
            ui.horizontal(|ui| bulk_row(ui));
        }
        ui.add_space(theme::SPACE_XS);
        let mut open_id: Option<String> = None;
        let mut action: Option<(String, SubAct)> = None;
        egui::ScrollArea::vertical()
            .id_salt(("subagents-tab", sid))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for sub in &list {
                    let out = sub_row(
                        ui,
                        sid,
                        sub,
                        selected_sub.as_deref() == Some(sub.id.as_str()),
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
            self.subagent_ui.focus = Some((sid, sub_id));
            self.subagent_ui.draft.clear();
        }
        if let Some(batch) = batch_act
            && let Some((cwd, agent_sid)) = self.subagent_session_target(sid)
        {
            let mut any_sent = false;
            for sub in &list {
                let matches = match batch {
                    SubAct::Pause => {
                        matches!(sub.status, SubagentStatus::Running | SubagentStatus::Queued)
                    }
                    SubAct::Resume => sub.status == SubagentStatus::Paused,
                    SubAct::Cancel => sub.status.is_active(),
                };
                if matches {
                    any_sent |= match batch {
                        SubAct::Pause => crate::slim::subagent_pause(&cwd, &agent_sid, &sub.id),
                        SubAct::Resume => crate::slim::subagent_resume(&cwd, &agent_sid, &sub.id),
                        SubAct::Cancel => crate::slim::subagent_cancel(&cwd, &agent_sid, &sub.id),
                    };
                }
            }
            if !any_sent {
                self.toast("Não consegui falar com os subagentes: o motor desta conversa não está rodando.");
            }
        }
        if let Some((id, act)) = action
            && let Some((cwd, agent_sid)) = self.subagent_session_target(sid)
        {
            let sent = match act {
                SubAct::Pause => crate::slim::subagent_pause(&cwd, &agent_sid, &id),
                SubAct::Resume => crate::slim::subagent_resume(&cwd, &agent_sid, &id),
                SubAct::Cancel => crate::slim::subagent_cancel(&cwd, &agent_sid, &id),
            };
            if !sent {
                self.toast(
                    "Não consegui falar com o subagente: o motor desta conversa não está rodando.",
                );
            }
        }
    }

    /// Quando subagentes começam na conversa aberta e o painel direito está fechado, ele abre na
    /// aba "Subagentes". Uma vez por lote: fechando o painel, ele não volta até todos terminarem.
    /// Painel já aberto em outra aba fica como está (a aba nova aparece com a contagem).
    pub(in crate::app) fn auto_open_subagents_panel(&mut self) {
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let active = self
            .with_session_subagents(sid, |list| list.iter().any(|s| s.status.is_active()))
            .unwrap_or(false);
        if !active {
            self.subagent_ui.panel_opened.remove(&sid);
            return;
        }
        if !self.subagent_ui.panel_opened.insert(sid) || self.swarm_panel_shown() {
            return;
        }
        if !self.store.settings.show_workspace {
            self.store.settings.show_workspace = true;
            self.ws.tab = Some(WsTab::Subagents);
            self.mark_dirty();
        }
    }

    /// Só para a foto de conferência (`SLIM_DESKTOP_SHOT_VIEW=subagents[-selected]`):
    /// cinco subagentes de exemplo na conversa aberta, um em cada estado.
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
        };
        let sub = |id: &str,
                   role: &str,
                   status: SubagentStatus,
                   activity: &str,
                   steps: Vec<crate::slim::SubagentStep>,
                   secs: u64,
                   queued: usize| SubagentInfo {
            id: id.into(),
            role: role.into(),
            prompt_summary: String::new(),
            mode: slim_core::OperatingMode::Auto,
            status,
            activity: activity.into(),
            steps,
            live_text: String::new(),
            result: None,
            error: None,
            elapsed_ms: secs * 1000,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            model: None,
            worktree_path: None,
            pending_steers: 0,
            queued_messages: queued,
        };
        let list = vec![
            sub(
                "a",
                "Auditar autenticação",
                SubagentStatus::Running,
                "read · src/auth.rs",
                vec![
                    step("grep", "token", false),
                    step("read", "src/auth.rs", true),
                ],
                38,
                0,
            ),
            sub(
                "b",
                "Testes de integração",
                SubagentStatus::Running,
                "bash · cargo test",
                vec![step("bash", "cargo test --bin slim-desktop", true)],
                75,
                2,
            ),
            sub(
                "c",
                "Revisar cobrança",
                SubagentStatus::Paused,
                "Pausado",
                vec![step("read", "billing.rs", false)],
                21,
                0,
            ),
            sub(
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
            sub(
                "e",
                "Lint do workspace",
                SubagentStatus::Failed,
                "Falhou",
                vec![step("bash", "cargo clippy", false)],
                0,
                0,
            ),
        ];
        let mut list = list;
        list[1].live_text = "### Resultado parcial\n\n- **H-014** (`drop_chunk`) confirmado como primitiva entre papéis\n- `freeze_chunk` bloqueado pela licença\n\nNenhum caminho novo além de `anon.set_shift`.".into();
        list[1].input_tokens = 18_400;
        crate::slim::demo_live_subagents(&cwd, DEMO_ID, list);
        if view == "subagents-selected" {
            self.subagent_ui.focus = Some((sid, "b".into()));
        }
        // O agente preso na chamada, esperando os subagentes (com `demo_stall`, o aviso deles).
        if view == "subagents-waiting"
            && let Some(s) = self.store.session_mut(sid)
        {
            let now = store::now_ms();
            s.messages.push(Msg::Tool {
                id: "demo-espera".into(),
                name: "subagent".into(),
                input: r#"{"role":"Auditar autenticação"}"#.into(),
                output: None,
                is_error: false,
                started_ms: now,
                ended_ms: 0,
            });
        }
    }

    /// O chip dos subagentes da conversa pai: quantos rodam, estão em pausa ou já terminaram.
    pub(in crate::app) fn subagents_part(&self, sid: u64) -> Option<(TrayChip, Vec<SubagentInfo>)> {
        let dismissed = self.subagent_ui.dismissed.get(&sid);
        let visible: Vec<SubagentInfo> = self
            .with_session_subagents(sid, |list| {
                list.iter()
                    .filter(|s| {
                        s.status.is_active() || !dismissed.is_some_and(|set| set.contains(&s.id))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if visible.is_empty() {
            return None;
        }
        let count = |f: fn(SubagentStatus) -> bool| visible.iter().filter(|s| f(s.status)).count();
        let running = count(|st| matches!(st, SubagentStatus::Running | SubagentStatus::Queued));
        let paused = count(|st| st == SubagentStatus::Paused);
        let failed = count(|st| st == SubagentStatus::Failed);
        let ended = running + paused == 0;
        let chip = TrayChip {
            text: subagents_summary(running, paused, visible.len(), failed),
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
        Some((chip, visible))
    }

    /// Tira da bandeja os subagentes que já terminaram.
    pub(in crate::app) fn dismiss_subagents(&mut self, sid: u64, visible: &[SubagentInfo]) {
        self.subagent_ui.dismissed.entry(sid).or_default().extend(
            visible
                .iter()
                .filter(|s| s.status.is_terminal())
                .map(|s| s.id.clone()),
        );
    }

    /// A lista do chip dos subagentes: acompanha e controla cada um (`Pausar`/`Retomar`,
    /// `Intervir` com `steer`/`fila`, `Cancelar` e `Abrir`).
    pub(in crate::app) fn subagents_body(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        visible: &[SubagentInfo],
    ) {
        let p = self.theme.palette;
        let reduce = self.store.settings.reduce_motion;
        let mut open_detail: Option<String> = None;
        let mut pause_id: Option<String> = None;
        let mut resume_id: Option<String> = None;
        let mut cancel_id: Option<String> = None;
        let mut toggle_inline_steer: Option<String> = None;
        let mut send_inline: Option<(String, String, bool)> = None;
        ui.spacing_mut().item_spacing.y = 3.0;
        for sub in visible {
            let (r, row_resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
            let hovered = ui.rect_contains_pointer(r);
            let h = anim(ui, row_resp.id.with(("sub-row", &sub.id)), hovered);
            if h > 0.0 {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(theme::ROW_RADIUS),
                    p.hover.gamma_multiply(h),
                );
            }
            let inline_open = self
                .subagent_ui
                .inline_steer_for
                .as_ref()
                .is_some_and(|(s, id)| *s == sid && id == &sub.id)
                && sub.status.is_active();
            let right_edge;
            {
                let mut bar = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(r.shrink2(Vec2::new(4.0, 0.0)))
                        .layout(Layout::right_to_left(Align::Center)),
                );
                bar.spacing_mut().item_spacing.x = 3.0;
                // As ações só entram com o mouse na linha (ou com a intervenção aberta): em
                // repouso ficam o título inteiro e o tempo, e um clique no título abre o subagente.
                let actions = hovered || inline_open;
                if actions && sub.status.is_active() {
                    if Btn::new("Cancelar", Kind::Ghost)
                        .small()
                        .show(&mut bar, &p)
                        .on_hover_text("Cancela apenas este subagente")
                        .clicked()
                    {
                        cancel_id = Some(sub.id.clone());
                    }
                    if Btn::new("Intervir", Kind::Ghost)
                        .small()
                        .show(&mut bar, &p)
                        .on_hover_text(
                            "Enviar mensagem imediata (steer) ou na fila sem precisar pausar",
                        )
                        .clicked()
                    {
                        toggle_inline_steer = Some(sub.id.clone());
                    }
                    if sub.status == SubagentStatus::Paused {
                        if Btn::new("Retomar", Kind::Secondary)
                            .small()
                            .show(&mut bar, &p)
                            .clicked()
                        {
                            resume_id = Some(sub.id.clone());
                        }
                    } else if Btn::new("Pausar", Kind::Ghost)
                        .small()
                        .show(&mut bar, &p)
                        .on_hover_text("Congela antes do próximo passo sem gastar tokens")
                        .clicked()
                    {
                        pause_id = Some(sub.id.clone());
                    }
                }
                if actions {
                    if Btn::new("Abrir", Kind::Ghost)
                        .small()
                        .show(&mut bar, &p)
                        .on_hover_text("Ver atividade completa deste subagente em tempo real")
                        .clicked()
                    {
                        open_detail = Some(sub.id.clone());
                    }
                    bar.add_space(theme::SPACE_XS);
                }
                let meta = format!("{}p · {}", sub.steps.len(), fmt_secs(sub.elapsed_ms / 1000));
                let mr = bar.add(
                    egui::Label::new(RichText::new(meta).size(theme::FS_CAPTION).color(p.text3))
                        .extend(),
                );
                right_edge = mr.rect.left() - 8.0;
            }
            let icon_c = egui::pos2(r.left() + DOCK_ICON_X, r.center().y);
            paint_subagent_status_icon(ui, icon_c, sub.status, &p, reduce);
            let left_x = r.left() + DOCK_TEXT_X;
            let avail = (right_edge - left_x).max(0.0);
            let role_r = paint_elided(
                ui.painter(),
                egui::pos2(left_x, r.center().y),
                &sub.role,
                theme::medium(theme::FS_SMALL),
                if sub.status.is_active() {
                    p.ink
                } else {
                    p.text2
                },
                (avail * 0.45).max(80.0).min(avail),
            );
            let act_x = role_r.right() + 8.0;
            let act_w = (right_edge - act_x).max(0.0);
            if act_w > 32.0 {
                let act_txt = if sub.queued_messages > 0 {
                    format!("{} · {} na fila", sub.activity, sub.queued_messages)
                } else {
                    sub.activity.clone()
                };
                paint_elided(
                    ui.painter(),
                    egui::pos2(act_x, r.center().y),
                    &act_txt,
                    FontId::proportional(theme::FS_CAPTION),
                    p.text3,
                    act_w,
                );
            }
            // Clique na área do título também abre o subagente.
            let title_hit =
                egui::Rect::from_min_max(r.min, egui::pos2(right_edge.max(r.left()), r.bottom()));
            if ui
                .interact(title_hit, row_resp.id.with("open-hit"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                open_detail = Some(sub.id.clone());
            }

            // Mini-campo inline de intervenção rápida quando acionado.
            if inline_open {
                ui.horizontal(|ui| {
                    ui.add_space(DOCK_TEXT_X);
                    let field_id = Id::unique(("sub-inline-steer", sid, &sub.id));
                    let w = (ui.available_width() - 180.0).max(140.0);
                    let resp = egui::Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0, p.border_strong))
                        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                        .inner_margin(Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.subagent_ui.draft)
                                    .id(field_id)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(w)
                                    .font(FontId::proportional(theme::FS_SMALL))
                                    .hint_text(
                                        RichText::new("Orientar subagente… (Enter intervém agora)")
                                            .color(p.text3),
                                    ),
                            )
                        })
                        .inner;
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let ready = !self.subagent_ui.draft.trim().is_empty();
                    if ready
                        && (enter
                            || Btn::new("Agora", Kind::Secondary)
                                .small()
                                .show(ui, &p)
                                .on_hover_text("Intervenção imediata (steer); retoma se pausado")
                                .clicked())
                    {
                        send_inline = Some((
                            sub.id.clone(),
                            self.subagent_ui.draft.trim().to_string(),
                            true,
                        ));
                    }
                    if ready
                        && Btn::new("Na fila", Kind::Ghost)
                            .small()
                            .show(ui, &p)
                            .on_hover_text("Executa logo após a etapa atual deste subagente")
                            .clicked()
                    {
                        send_inline = Some((
                            sub.id.clone(),
                            self.subagent_ui.draft.trim().to_string(),
                            false,
                        ));
                    }
                    if icon_button(ui, "✕", "Fechar", &p).clicked() {
                        self.subagent_ui.inline_steer_for = None;
                    }
                });
            }
        }

        if let Some(id) = open_detail {
            self.subagent_ui.focus = Some((sid, id));
            self.subagent_ui.draft.clear();
        }
        if let Some(id) = toggle_inline_steer {
            if self
                .subagent_ui
                .inline_steer_for
                .as_ref()
                .is_some_and(|(s, cur)| *s == sid && cur == &id)
            {
                self.subagent_ui.inline_steer_for = None;
            } else {
                self.subagent_ui.inline_steer_for = Some((sid, id));
                self.subagent_ui.draft.clear();
            }
        }
        if let Some((cwd, agent_sid)) = self.subagent_session_target(sid) {
            let mut failed = false;
            if let Some(id) = pause_id {
                failed |= !crate::slim::subagent_pause(&cwd, &agent_sid, &id);
            }
            if let Some(id) = resume_id {
                failed |= !crate::slim::subagent_resume(&cwd, &agent_sid, &id);
            }
            if let Some(id) = cancel_id {
                failed |= !crate::slim::subagent_cancel(&cwd, &agent_sid, &id);
            }
            if let Some((id, msg, steer)) = send_inline {
                if crate::slim::subagent_message(&cwd, &agent_sid, &id, msg, steer) {
                    self.subagent_ui.draft.clear();
                    self.subagent_ui.inline_steer_for = None;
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
    }

    /// Visão dedicada em tempo real ao clicar em um subagente na sidebar ou na faixa ativa.
    /// Retorna `true` se assumiu a renderização da área principal da conversa.
    pub(in crate::app) fn subagent_detail_view(&mut self, ui: &mut Ui, sid: u64) -> bool {
        let Some((focus_sid, sub_id)) = self.subagent_ui.focus.clone() else {
            return false;
        };
        if focus_sid != sid {
            return false;
        }
        let Some(sub) = self
            .with_session_subagents(sid, |list| list.iter().find(|s| s.id == sub_id).cloned())
            .flatten()
        else {
            self.subagent_ui.focus = None;
            return false;
        };
        let p = self.theme.palette;
        let reduce = self.store.settings.reduce_motion;
        let parent_title = self
            .store
            .session(sid)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Conversa".into());
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending).max(280.0);
        let side = ((full - col) / 2.0).max(16.0);

        enum SubAct {
            Pause,
            Resume,
            Cancel,
        }
        let mut go_back = false;
        let mut sub_act: Option<SubAct> = None;
        let mut send_msg: Option<(String, bool)> = None;

        // Barra superior contextual com volta em 1 clique para a conversa pai + controles ao vivo.
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(col);
                ui.add_space(theme::SPACE_S);
                card(
                    ui,
                    p.raised,
                    p.border,
                    theme::CARD_RADIUS,
                    Margin {
                        left: 8,
                        right: 8,
                        top: 6,
                        bottom: 6,
                    },
                    |ui| {
                        // Da direita para a esquerda: os controles ocupam o que precisam e o
                        // nome do subagente fica com o resto, cortado com reticências (antes,
                        // numa coluna estreita, um lado era pintado por cima do outro).
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if sub.status.is_active() {
                                    if Btn::new("Cancelar", Kind::Quiet)
                                        .small()
                                        .show(ui, &p)
                                        .clicked()
                                    {
                                        sub_act = Some(SubAct::Cancel);
                                    }
                                    if sub.status == SubagentStatus::Paused {
                                        if Btn::new("Retomar", Kind::Secondary)
                                            .small()
                                            .show(ui, &p)
                                            .clicked()
                                        {
                                            sub_act = Some(SubAct::Resume);
                                        }
                                    } else if Btn::new("Pausar", Kind::Secondary)
                                        .small()
                                        .show(ui, &p)
                                        .clicked()
                                    {
                                        sub_act = Some(SubAct::Pause);
                                    }
                                }
                                let tok = sub.input_tokens + sub.output_tokens;
                                let meta = if tok > 0 && col >= DETAIL_ROOMY_W {
                                    if sub.cache_read_tokens > 0 && sub.input_tokens > 0 {
                                        let hit = (sub.cache_read_tokens.saturating_mul(100)
                                            / sub.input_tokens)
                                            .min(100);
                                        format!(
                                            "{} · {} tokens · {}% cache",
                                            fmt_secs(sub.elapsed_ms / 1000),
                                            crate::agent::int_br(tok),
                                            hit
                                        )
                                    } else {
                                        format!(
                                            "{} · {} tokens",
                                            fmt_secs(sub.elapsed_ms / 1000),
                                            crate::agent::int_br(tok)
                                        )
                                    }
                                } else {
                                    fmt_secs(sub.elapsed_ms / 1000)
                                };
                                ui.label(
                                    RichText::new(meta).size(theme::FS_CAPTION).color(p.text3),
                                );
                                // Estreito, o ícone ao lado do nome já diz o estado.
                                if col >= DETAIL_ROOMY_W {
                                    let (sc, status_lbl) = subagent_status_style(sub.status, &p);
                                    providers::pill(ui, status_lbl, sc, 1.0);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    // Estreito, o título da conversa já está no topo da janela.
                                    let back = if col >= DETAIL_ROOMY_W {
                                        elide_chars(&parent_title, 26)
                                    } else {
                                        "Voltar".to_string()
                                    };
                                    if Btn::new(&format!("← {back}"), Kind::Ghost)
                                        .small()
                                        .show(ui, &p)
                                        .on_hover_text("Voltar para a conversa principal")
                                        .clicked()
                                    {
                                        go_back = true;
                                    }
                                    let (ir, _) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                    paint_subagent_status_icon(
                                        ui,
                                        ir.center(),
                                        sub.status,
                                        &p,
                                        reduce,
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&sub.role)
                                                .font(theme::medium(theme::FS_UI)),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&sub.role);
                                });
                            });
                        });
                    },
                );
            });
        });

        ui.add_space(theme::SPACE_M);
        // Altura do campo de orientação (uma linha, legenda e botões) mais a folga até a borda.
        let composer_reserve = if sub.status.is_active() { 112.0 } else { 16.0 };
        let body_h = (ui.available_height() - composer_reserve).max(120.0);

        egui::ScrollArea::vertical()
            .id_salt(("subagent-detail", sid, &sub.id))
            .max_height(body_h)
            .auto_shrink([false, false])
            .stick_to_bottom(sub.status.is_active())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        // Tarefa delegada ao subagente.
                        if !sub.prompt_summary.is_empty() {
                            card(
                                ui,
                                p.surface,
                                p.border,
                                theme::CARD_RADIUS,
                                theme::CARD_PAD,
                                |ui| {
                                    ui.label(
                                        RichText::new("Tarefa delegada")
                                            .size(theme::FS_CAPTION)
                                            .color(p.text3),
                                    );
                                    ui.add_space(theme::SPACE_XXS);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&sub.prompt_summary)
                                                .size(theme::FS_SMALL)
                                                .color(p.text2),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        }
                        // Mini-timeline de passos em tempo real.
                        if !sub.steps.is_empty() {
                            ui.label(
                                RichText::new(format!("Passos ({})", sub.steps.len()))
                                    .size(theme::FS_CAPTION)
                                    .color(p.text3),
                            );
                            card(
                                ui,
                                p.raised,
                                p.border,
                                theme::CARD_RADIUS,
                                theme::CARD_PAD,
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    for step in &sub.steps {
                                        let (r, _) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 22.0),
                                            Sense::hover(),
                                        );
                                        let ic_pos = egui::pos2(r.left() + 8.0, r.center().y);
                                        if step.running {
                                            if reduce {
                                                ui.painter().circle_filled(ic_pos, 3.0, p.accent);
                                            } else {
                                                spinner(ui, ic_pos, 3.8, p.accent);
                                            }
                                        } else if step.is_error {
                                            paint_icon(
                                                ui.painter(),
                                                ic_pos,
                                                "fail",
                                                11.5,
                                                p.danger,
                                            );
                                        } else {
                                            paint_icon(
                                                ui.painter(),
                                                ic_pos,
                                                ToolKind::from_name(&step.name).icon(),
                                                12.0,
                                                p.text3,
                                            );
                                        }
                                        let dur = if step.running {
                                            "...".to_string()
                                        } else {
                                            fmt_ms(step.duration_ms)
                                        };
                                        let dg = ui.painter().layout_no_wrap(
                                            dur,
                                            FontId::proportional(theme::FS_CAPTION),
                                            p.text3,
                                        );
                                        let dx = r.right() - dg.size().x - 4.0;
                                        ui.painter().galley(
                                            egui::pos2(dx, r.center().y - dg.size().y / 2.0),
                                            dg,
                                            p.text3,
                                        );
                                        let label = if step.target.is_empty() {
                                            step.name.clone()
                                        } else {
                                            format!("{} · {}", step.name, step.target)
                                        };
                                        paint_elided(
                                            ui.painter(),
                                            egui::pos2(r.left() + 22.0, r.center().y),
                                            &label,
                                            FontId::proportional(theme::FS_SMALL),
                                            if step.is_error {
                                                p.danger
                                            } else if step.running {
                                                p.ink
                                            } else {
                                                p.text2
                                            },
                                            (dx - r.left() - 30.0).max(0.0),
                                        );
                                    }
                                },
                            );
                        }
                        // Atividade atual ao vivo.
                        if sub.status.is_active() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                paint_subagent_status_icon(ui, ir.center(), sub.status, &p, reduce);
                                ui.label(
                                    RichText::new(&sub.activity)
                                        .size(theme::FS_SMALL)
                                        .color(p.text2),
                                );
                                if sub.pending_steers > 0 {
                                    providers::pill(
                                        ui,
                                        &plural(
                                            sub.pending_steers,
                                            "intervenção pendente",
                                            "intervenções pendentes",
                                        ),
                                        p.accent,
                                        1.0,
                                    );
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
                        }
                        // Saída em streaming ou resultado final.
                        let body = sub
                            .result
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                (!sub.live_text.trim().is_empty()).then_some(sub.live_text.as_str())
                            });
                        if let Some(text) = body {
                            card(
                                ui,
                                p.raised,
                                p.border,
                                theme::CARD_RADIUS,
                                theme::CARD_PAD,
                                |ui| {
                                    // O subagente escreve em Markdown, como o agente principal.
                                    let den = theme::chat_density(self.store.settings.compact_chat);
                                    let live =
                                        sub.result.as_deref().is_none_or(|r| r.trim().is_empty());
                                    let cache = if live {
                                        &mut self.subagent_ui.live_md
                                    } else {
                                        &mut self.tcache.md
                                    };
                                    if live && cache.len() >= 8 {
                                        cache.clear();
                                    }
                                    markdown_lite_cached_styled(
                                        ui,
                                        text,
                                        &p,
                                        cache,
                                        MdStyle::of(&den, theme::FS_READ, den.line_height),
                                    );
                                },
                            );
                        }
                        if let Some(err) = &sub.error {
                            card(
                                ui,
                                p.raised.lerp_to_gamma(p.danger, 0.06),
                                p.danger.gamma_multiply(0.35),
                                theme::CARD_RADIUS,
                                theme::CARD_PAD,
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(err)
                                                .size(theme::FS_SMALL)
                                                .color(p.danger),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                },
                            );
                        }
                        ui.add_space(theme::SPACE_L);
                    });
                });
            });

        // Composer dedicado para intervir no subagente (Enter = na fila, ⌥ Enter / Intervir agora = steer imediato).
        if sub.status.is_active() {
            ui.add_space(theme::SPACE_S);
            ui.horizontal(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    let edit_id = Id::unique(("subagent-composer", sid, &sub.id));
                    let focused = ui.memory(|m| m.has_focus(edit_id));
                    let alt_enter =
                        focused && consume_exact_key(ui, egui::Modifiers::ALT, Key::Enter);
                    let plain_enter =
                        focused && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter);
                    card(
                        ui,
                        p.raised,
                        if focused { p.border_strong } else { p.border },
                        theme::COMPOSER_RADIUS,
                        Margin {
                            left: 12,
                            right: 8,
                            top: 8,
                            bottom: 8,
                        },
                        |ui| {
                            // Curtos para caberem numa linha: as teclas ficam na legenda de baixo.
                            let (hint, keys) = if sub.status == SubagentStatus::Paused {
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
                            ui.add(
                                TextEdit::multiline(&mut self.subagent_ui.draft)
                                    .id(edit_id)
                                    .frame(egui::Frame::NONE)
                                    .desired_rows(1)
                                    .desired_width(f32::INFINITY)
                                    .font(FontId::proportional(theme::FS_UI))
                                    .hint_text(RichText::new(hint).color(p.text3)),
                            );
                            ui.add_space(theme::SPACE_S);
                            ui.horizontal(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let ready = !self.subagent_ui.draft.trim().is_empty();
                                    let steer_lbl = if sub.status == SubagentStatus::Paused {
                                        "Enviar e retomar"
                                    } else {
                                        "Intervir agora"
                                    };
                                    if ui
                                        .add_enabled_ui(ready, |ui| {
                                            Btn::new(steer_lbl, Kind::Primary)
                                                .small()
                                                .show(ui, &p)
                                                .clicked()
                                        })
                                        .inner
                                        || (ready && alt_enter)
                                    {
                                        send_msg =
                                            Some((self.subagent_ui.draft.trim().to_string(), true));
                                    }
                                    if sub.status != SubagentStatus::Paused
                                        && (ui
                                            .add_enabled_ui(ready, |ui| {
                                                Btn::new("Na fila", Kind::Secondary)
                                                    .small()
                                                    .show(ui, &p)
                                                    .clicked()
                                            })
                                            .inner
                                            || (ready && plain_enter))
                                    {
                                        send_msg = Some((
                                            self.subagent_ui.draft.trim().to_string(),
                                            false,
                                        ));
                                    } else if sub.status == SubagentStatus::Paused
                                        && ready
                                        && plain_enter
                                    {
                                        send_msg =
                                            Some((self.subagent_ui.draft.trim().to_string(), true));
                                    }
                                    // A legenda fica com o que sobrar ao lado dos botões.
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(keys)
                                                    .size(theme::FS_CAPTION)
                                                    .color(p.text3),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                            });
                        },
                    );
                });
            });
        }

        if go_back {
            self.subagent_ui.focus = None;
        }
        if let Some((cwd, agent_sid)) = self.subagent_session_target(sid) {
            let mut failed = match sub_act {
                Some(SubAct::Pause) => !crate::slim::subagent_pause(&cwd, &agent_sid, &sub.id),
                Some(SubAct::Resume) => !crate::slim::subagent_resume(&cwd, &agent_sid, &sub.id),
                Some(SubAct::Cancel) => !crate::slim::subagent_cancel(&cwd, &agent_sid, &sub.id),
                None => false,
            };
            if let Some((msg, steer)) = send_msg {
                if crate::slim::subagent_message(&cwd, &agent_sid, &sub.id, msg, steer) {
                    self.subagent_ui.draft.clear();
                    self.toast(if steer {
                        "Instrução enviada ao subagente."
                    } else {
                        "Instrução colocada na fila do subagente."
                    });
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
        true
    }
}
