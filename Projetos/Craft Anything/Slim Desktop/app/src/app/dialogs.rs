use super::*;

impl App {
    pub(in crate::app) fn dialogs(&mut self, ctx: &egui::Context) {
        // O fundo escurece ao abrir e clareia ao fechar; na aba Fundo suaviza para mostrar a prévia.
        let preview_active = matches!(self.dlg.dialog, Some(Dialog::Settings))
            && self.dlg.settings_tab == SettingsTab::Backdrop;
        self.backdrop.preview_active = preview_active;
        let dim = ctx.animate_bool_with_time(
            Id::unique("dialog-dim"),
            self.dlg.dialog.is_some(),
            MODAL_ANIM_S as f32,
        );
        let preview = ctx.animate_bool_with_time(
            Id::unique("dialog-backdrop-preview"),
            preview_active,
            theme::MOTION_MOVE,
        );
        if dim > 0.0 {
            let base = if self.theme.palette.dark {
                160.0 - 68.0 * preview
            } else {
                96.0 - 44.0 * preview
            };
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                Id::unique("dialog-backdrop"),
            ))
            .rect_filled(
                ctx.content_rect(),
                0.0,
                Color32::from_black_alpha((base * dim) as u8),
            );
        }
        self.dialog_leaving(ctx);
        let Some(mut dialog) = self.dlg.dialog.take() else {
            self.dlg.since = None;
            self.dlg.focus_entered = false;
            self.dlg.opener_focus = None;
            self.dlg.folder_pick.clear();
            // O próximo diálogo abre na própria altura, sem deslizar da altura deste.
            eased_height_forget(ctx, Id::unique(DIALOG_HEIGHT_ID));
            return;
        };
        if self.dlg.since.is_none() {
            if self.dlg.opener_focus.is_none() {
                self.dlg.opener_focus = ctx.memory(|m| m.focused());
            }
            self.dlg.focus_entered = false;
        }
        let since = *self.dlg.since.get_or_insert_with(|| ctx.input(|i| i.time));
        let t = anim_progress(ctx, since, MODAL_ANIM_S);
        let mut keep = true;
        let mut first_focus = None;
        let resp = egui::Modal::new(ids::dialog())
            .backdrop_color(Color32::TRANSPARENT)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.multiply_opacity(t);
                keep = self.dialog_card(ui, &mut dialog, DIALOG_HEIGHT_ID, &mut first_focus);
            });
        if t < 1.0 {
            ctx.transform_layer_shapes(
                resp.response.layer_id,
                modal_motion(resp.response.rect, t, 10.0),
            );
        }
        if resp.should_close() {
            keep = false;
        }
        if keep && self.dlg.dialog.is_none() {
            let modal_layer = resp.response.layer_id;
            if !self.dlg.focus_entered {
                if let Some(target) = first_focus {
                    ctx.memory_mut(|m| m.request_focus(target));
                }
                self.dlg.focus_entered = true;
            } else if !egui::Popup::is_any_open(ctx)
                && let Some(target) = first_focus
                && let Some(fid) = ctx.memory(|m| m.focused())
                && ctx
                    .read_response(fid)
                    .is_some_and(|r| r.layer_id != modal_layer)
            {
                ctx.memory_mut(|m| m.request_focus(target));
            }
            self.dlg.dialog = Some(dialog);
            return;
        }
        if self.dlg.dialog.is_some() {
            self.dlg.since = None;
        } else {
            if let Some(prev) = self.dlg.opener_focus.take() {
                ctx.memory_mut(|m| m.request_focus(prev));
            }
            self.dlg.focus_entered = false;
        }
        if motion(ctx, 1.0) > 0.0 {
            eased_height_forget(ctx, Id::unique(DIALOG_EXIT_HEIGHT_ID));
            self.dlg.exit = Some((dialog, ctx.input(|i| i.time)));
        }
    }

    /// O diálogo que acabou de fechar, encolhendo e sumindo sem interceptar cliques, teclado ou foco.
    pub(in crate::app) fn dialog_leaving(&mut self, ctx: &egui::Context) {
        let Some((mut dialog, since)) = self.dlg.exit.take() else {
            return;
        };
        let t = 1.0 - anim_progress(ctx, since, MODAL_EXIT_S);
        if t <= 0.0 {
            return;
        }
        let events = ctx.input_mut(|i| std::mem::take(&mut i.events));
        let focused = ctx.memory(|m| m.focused());
        let out = egui::Area::new(ids::dialog_exit())
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .interactable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(t);
                let mut ignored = None;
                self.dialog_card(ui, &mut dialog, DIALOG_EXIT_HEIGHT_ID, &mut ignored);
            });
        ctx.input_mut(|i| i.events = events);
        ctx.memory_mut(|m| match (focused, m.focused()) {
            (Some(was), now) if now != Some(was) => m.request_focus(was),
            (None, Some(now)) => m.surrender_focus(now),
            _ => {}
        });
        ctx.transform_layer_shapes(
            out.response.layer_id,
            modal_motion(out.response.rect, t, -6.0),
        );
        self.dlg.exit = Some((dialog, since));
    }

    /// O cartão do diálogo e o que ele mostra; devolve se continua aberto.
    pub(in crate::app) fn dialog_card(
        &mut self,
        ui: &mut Ui,
        dialog: &mut Dialog,
        height: &'static str,
        first_focus: &mut Option<Id>,
    ) -> bool {
        let p = self.theme.palette;
        let mut keep = true;
        let border = if p.dark {
            p.border
        } else {
            p.border.gamma_multiply(0.5)
        };
        let margin = if matches!(dialog, Dialog::CommandPalette { .. }) {
            theme::SPACE_M
        } else if matches!(dialog, Dialog::Settings) {
            0.0
        } else {
            theme::SPACE_XXL
        };
        egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(theme::RADIUS_XL))
            .shadow(theme::shadow_modal(&p))
            .inner_margin(Margin::same(margin as i8))
            .show(ui, |ui| {
                eased_height(ui, Id::unique(height), |ui| {
                    ui.set_width(match *dialog {
                        Dialog::Settings => (ui.ctx().content_rect().width() - 96.0).clamp(480.0, 860.0),
                        Dialog::NewProject { .. } | Dialog::EditProject { .. } | Dialog::CommandPalette { .. } => 520.0,
                        _ => 420.0,
                    });
                    match dialog {
                        Dialog::NewProject { name, path, agent: kind, autonomy, error } => {
                            let (dir_name, sub) = {
                                let tr = path.trim();
                                if tr.is_empty() {
                                    (String::new(), "O agente trabalha direto numa pasta do seu computador.".into())
                                } else {
                                    (store::folder_name(Path::new(tr)), agent::short_path(Path::new(tr)))
                                }
                            };
                            let title = [name.trim(), &dir_name, "Novo projeto"].into_iter().find(|s| !s.is_empty()).unwrap();
                            let hint = if dir_name.is_empty() { "Fica com o nome da pasta se você não mudar" } else { &dir_name };
                            plate(ui, &p, 40.0, false, |pt, r| project_tile(pt, r, &p), title, &sub);
                            ui.add_space(theme::SPACE_XL);
                            let folder_resp = folder_field(ui, path, &mut self.dlg.folder_pick, &p);
                            *first_focus = Some(folder_resp.id);
                            field_label(ui, "Nome", &p);
                            text_field(ui, name, hint);
                            self.mode_fields(ui, kind, autonomy);
                            ui.add_space(theme::SPACE_XL);
                            let tr = path.trim();
                            let ready = !tr.is_empty();
                            let enter = ready && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                            let shown = error.clone();
                            footer(ui, &p, &shown, |ui| {
                                let btn = Btn::new("Criar projeto", Kind::Primary).enabled(ready).show(ui, &p).on_disabled_hover_text("Escolha a pasta primeiro");
                                if btn.clicked() || enter {
                                    let dir = PathBuf::from(tr);
                                    if tr.is_empty() {
                                        *error = "Escolha a pasta do projeto.".into();
                                    } else if !dir.is_dir() {
                                        *error = "Essa pasta não existe.".into();
                                    } else {
                                        let n = if name.trim().is_empty() { dir_name.clone() } else { name.clone() };
                                        self.create_project(&n, dir, *kind, autonomy.shown_for(*kind));
                                        keep = false;
                                    }
                                }
                                if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                    keep = false;
                                }
                                dialog_key_hints(ui, &p, &shown, ready, "cria");
                            });
                        }
                        Dialog::EditProject { id, name, path, agent: kind, model, provider, autonomy, error } => {
                            let sub = agent::short_path(Path::new(path.trim()));
                            plate(ui, &p, 40.0, false, |pt, r| project_tile(pt, r, &p), "Editar projeto", &sub);
                            ui.add_space(theme::SPACE_XL);
                            let folder_resp = folder_field(ui, path, &mut self.dlg.folder_pick, &p);
                            *first_focus = Some(folder_resp.id);
                            field_label(ui, "Nome", &p);
                            text_field(ui, name, "Nome do projeto");
                            self.mode_fields(ui, kind, autonomy);
                            self.edit_project_model_field(ui, model, provider);
                            ui.add_space(theme::SPACE_XL);
                            let ready = !name.trim().is_empty() && !path.trim().is_empty();
                            let enter = ready && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                            let shown = error.clone();
                            footer(ui, &p, &shown, |ui| {
                                let save_btn = Btn::new("Salvar", Kind::Primary)
                                    .enabled(ready)
                                    .show(ui, &p)
                                    .on_disabled_hover_text("Preencha o nome e a pasta");
                                if save_btn.clicked() || enter {
                                    let dir = PathBuf::from(path.trim());
                                    if name.trim().is_empty() {
                                        *error = "Dê um nome ao projeto.".into();
                                    } else if !dir.is_dir() {
                                        *error = "Essa pasta não existe.".into();
                                    } else {
                                        self.apply_edit_project(*id, name, dir, *kind, model, provider, *autonomy);
                                        keep = false;
                                    }
                                }
                                if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                    keep = false;
                                }
                                dialog_key_hints(ui, &p, &shown, ready, "salva");
                            });
                        }
                        Dialog::RenameSession { id, title, focus } => {
                            ui.label(RichText::new("Renomear sessão").font(theme::medium(theme::FS_TITLE)));
                            if let Some(name) = self.store.session(*id).and_then(|s| self.store.project(s.project_id)).map(|pr| pr.name.clone()) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (dot, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                                    paint_icon(ui.painter(), dot.center(), "📁", 13.5, p.text3);
                                    ui.label(RichText::new(name).size(theme::FS_SMALL).color(p.text3));
                                });
                            }
                            ui.add_space(theme::SPACE_L);
                            let resp = text_field(ui, title, "Título da sessão");
                            *first_focus = Some(resp.id);
                            if std::mem::take(focus) {
                                resp.request_focus();
                            }
                            ui.add_space(theme::SPACE_XL);
                            let ready = !title.trim().is_empty();
                            let enter = ready && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                            footer(ui, &p, "", |ui| {
                                let save_btn = Btn::new("Salvar", Kind::Primary)
                                    .enabled(ready)
                                    .show(ui, &p)
                                    .on_disabled_hover_text("Digite um título para a sessão");
                                if save_btn.clicked() || enter {
                                    if let Some(s) = self.store.session_mut(*id) {
                                        s.title = title.trim().to_string();
                                        s.title_custom = true;
                                    }
                                    self.mark_dirty();
                                    keep = false;
                                }
                                if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                    keep = false;
                                }
                                dialog_key_hints(ui, &p, "", ready, "salva");
                            });
                        }
                        Dialog::RemoveProject { id } => {
                            let (name, path) = self.store.project(*id).map(|pr| (pr.name.clone(), agent::short_path(&pr.path))).unwrap_or_default();
                            let n = self.store.sessions.iter().filter(|s| s.project_id == *id).count();
                            let mut lose = match n {
                                0 => "Ele não tem sessões.".to_string(),
                                1 => "A sessão dele some do app.".to_string(),
                                n => format!("As {n} sessões dele somem do app."),
                            };
                            let jobs: usize = self.store.sessions.iter().filter(|s| s.project_id == *id).map(|s| self.session_jobs(s.id)).sum();
                            if jobs > 0 {
                                lose = format!("{lose} {}", jobs_stop_text(jobs));
                            }
                            let keep_txt = "A pasta e os arquivos no seu computador não são tocados.";
                            let (decision, cancel_id) = confirm_dlg(ui, &p, "Remover da lista?", Some((&name, &path)), &lose, keep_txt, "Remover");
                            *first_focus = Some(cancel_id);
                            if let Some(ok) = decision {
                                if ok {
                                    self.remove_project_confirmed(*id);
                                }
                                keep = false;
                            }
                        }
                        Dialog::DeleteSession { id } => {
                            let (title, msgs, pid) = self.store.session(*id).map(|s| (s.title.clone(), s.messages.len(), s.project_id)).unwrap_or_default();
                            let pname = self.store.project(pid).map(|pr| pr.name.clone()).unwrap_or_default();
                            let sub = format!("{pname} · {}", plural(msgs, "mensagem", "mensagens"));
                            let coord = self.store.session(*id).and_then(|s| s.swarm.as_ref()).map(|l| l.member == crate::swarm::mentions::COORDINATOR);
                            let mut lose = match coord {
                                Some(true) => "A conversa some deste app e o swarm que ela coordena para.",
                                Some(false) => "A conversa some deste app e o agente sai do swarm (fica como removido).",
                                None => "A conversa some deste app.",
                            }
                            .to_string();
                            let jobs = self.session_jobs(*id);
                            if jobs > 0 {
                                lose = format!("{lose} {}", jobs_stop_text(jobs));
                            }
                            let keep_txt = "Os arquivos do projeto continuam como estão.";
                            let (decision, cancel_id) = confirm_dlg(ui, &p, "Excluir esta sessão?", Some((&title, &sub)), &lose, keep_txt, "Excluir");
                            *first_focus = Some(cancel_id);
                            if let Some(ok) = decision {
                                if ok {
                                    self.purge_session_runtime(*id);
                                    if self.view_key == Some(Some(*id)) {
                                        self.clear_active_view();
                                    }
                                    self.store.remove_session(*id);
                                    self.mark_dirty();
                                }
                                keep = false;
                            }
                        }
                        Dialog::RemoveAgent { swarm, name, lose } => {
                            let title = format!("Remover @{name} do swarm?");
                            let keep_txt = "A conversa dele continua na lista de sessões e o que já entrou na sua pasta fica.";
                            let (decision, cancel_id) = confirm_dlg(ui, &p, &title, None, lose, keep_txt, "Remover");
                            *first_focus = Some(cancel_id);
                            if let Some(ok) = decision {
                                if ok {
                                    self.swarm_remove_agent(swarm, name);
                                }
                                keep = false;
                            }
                        }
                        Dialog::Settings => {
                            let (close, tab_id) = self.settings_ui(ui);
                            *first_focus = tab_id;
                            keep = !close;
                        }
                        Dialog::CommandPalette { query, focus } => {
                            let (close, field_id) = self.command_palette_ui(ui, query, focus);
                            *first_focus = field_id;
                            keep = !close;
                        }
                        Dialog::CloseApp {
                            jobs,
                            subagents,
                            swarms,
                        } => {
                            let keep_txt = "As conversas ficam salvas e continuam quando o app abrir.";
                            let mut parts = Vec::new();
                            if *jobs > 0 {
                                parts.push(jobs_stop_text(*jobs));
                            }
                            if *subagents > 0 {
                                parts.push(if *subagents == 1 {
                                    "Há 1 subagente ativo que será encerrado ao fechar.".to_string()
                                } else {
                                    format!(
                                        "Há {subagents} subagentes ativos que serão encerrados ao fechar."
                                    )
                                });
                            }
                            if *swarms > 0 {
                                parts.push(if *swarms == 1 {
                                    "Há 1 swarm ativo (ou worktree em andamento) que será encerrado ao fechar.".to_string()
                                } else {
                                    format!(
                                        "Há {swarms} swarms ativos que serão encerrados ao fechar."
                                    )
                                });
                            }
                            let body_txt = parts.join(" ");
                            let (decision, cancel_id) = confirm_dlg(ui, &p, "Fechar o Slim Desktop?", None, &body_txt, keep_txt, "Fechar mesmo assim");
                            *first_focus = Some(cancel_id);
                            if let Some(ok) = decision {
                                if ok {
                                    self.close_confirmed = true;
                                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                keep = false;
                            }
                        }
                        Dialog::RewindTurn { sid, msg_idx, first_seq, prompt, has_checkpoint, restore_files, preview, error } => {
                            ui.label(RichText::new("Voltar para este turno?").font(theme::medium(theme::FS_TITLE)));
                            ui.add_space(theme::SPACE_L);
                            wrap_label(ui, &format!("\"{}\"", agent::clip(prompt.trim(), 140)), FontId::proportional(theme::FS_UI), p.text2, false);
                            ui.add_space(theme::SPACE_L);
                            if *has_checkpoint {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if switch(ui, &p, *restore_files, "Restaurar arquivos no disco").clicked() {
                                        *restore_files = !*restore_files;
                                    }
                                    ui.label(RichText::new("Restaurar arquivos no disco").size(theme::FS_UI).color(p.ink));
                                });
                                ui.add_space(theme::SPACE_XS);
                                let note = if !*restore_files {
                                    "Somente a conversa volta; os arquivos no disco permanecem intactos.".to_string()
                                } else {
                                    match *preview {
                                        Some((0, 0)) => "Nenhum arquivo difere do checkpoint deste turno.".to_string(),
                                        Some((r, rem)) => format!("{r} arquivo(s) restaurado(s), {rem} removido(s). Backup automático salvo antes."),
                                        None => "Restaura os arquivos do workspace para o início deste turno.".to_string(),
                                    }
                                };
                                wrap_label(ui, &note, FontId::proportional(theme::FS_SMALL), p.text2, false);
                            } else {
                                consequence(ui, &p, "Somente a conversa volta para este ponto e o prompt retorna para o campo.", "Este turno não possui checkpoint de disco.");
                            }
                            ui.add_space(theme::SPACE_XL);
                            let shown = error.clone();
                            footer(ui, &p, &shown, |ui| {
                                if Btn::new("Voltar", Kind::Primary).show(ui, &p).clicked()
                                    && self.execute_rewind_turn(*sid, *msg_idx, *first_seq, *restore_files, error)
                                {
                                    keep = false;
                                }
                                let cancel = Btn::new("Cancelar", Kind::Secondary).show(ui, &p);
                                *first_focus = Some(cancel.id);
                                if cancel.clicked() {
                                    keep = false;
                                }
                                dialog_key_hints(ui, &p, "", false, "");
                            });
                        }
                    }
                });
            });
        keep
    }

    fn edit_project_model_field(&mut self, ui: &mut Ui, model: &mut String, provider: &mut String) {
        let p = self.theme.palette;
        field_label(ui, "Modelo", &p);
        self.accounts.ensure_status();
        let pick_provider = self
            .accounts
            .active
            .or_else(|| {
                crate::accounts::by_key(provider).filter(|pr| self.accounts.is_connected(*pr))
            })
            .or_else(|| {
                crate::accounts::PROVIDERS
                    .iter()
                    .map(|m| m.login)
                    .find(|pr| self.accounts.is_connected(*pr))
            });
        let pick_models: Vec<crate::accounts::Model> = pick_provider
            .and_then(|pr| self.accounts.catalog(pr))
            .map(|c| c.models.clone())
            .unwrap_or_default();
        if pick_models.is_empty() {
            text_field(ui, model, "padrão do agente");
            return;
        }
        ui.horizontal(|ui| {
            let choose = Btn::new("Escolher", Kind::Secondary).chevron();
            let w =
                (ui.available_width() - choose.width(ui) - ui.spacing().item_spacing.x).max(120.0);
            ui.add(
                TextEdit::singleline(model)
                    .desired_width(w)
                    .margin(FIELD_PAD)
                    .hint_text("padrão do agente"),
            );
            let resp = choose
                .show(ui, &p)
                .on_hover_text("Escolher da lista de modelos conectados");
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_width(theme::MENU_WIDTH);
                ui.spacing_mut().item_spacing.y = 2.0;
                if (MenuRow {
                    title: "Modelo padrão",
                    selected: model.trim().is_empty(),
                    ..MenuRow::default()
                })
                .show(ui, &p)
                .clicked()
                {
                    model.clear();
                    provider.clear();
                }
                menu_rule(ui, &p);
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for m in &pick_models {
                            let title = if m.name.is_empty() { &m.id } else { &m.name };
                            let ctx_s = crate::accounts::context_label(m.context_tokens);
                            if (MenuRow {
                                title,
                                trailing: &ctx_s,
                                selected: model.trim() == m.id,
                                ..MenuRow::default()
                            })
                            .show(ui, &p)
                            .clicked()
                            {
                                *model = m.id.clone();
                                *provider = pick_provider
                                    .map(|pr| crate::accounts::meta(pr).store_key.to_string())
                                    .unwrap_or_default();
                            }
                        }
                    });
            });
        });
    }

    fn clear_active_view(&mut self) {
        self.clear_composer();
        self.comp.tray_rect = None;
        self.view_key = None;
    }

    pub(in crate::app) fn purge_session_runtime(&mut self, sid: u64) {
        self.drop_runs(sid);
        self.swarm_session_deleted(sid);
        self.clear_session_reviews(sid);
        self.cleanup_session_lane(sid);
        self.clear_session_assist(sid);
        self.tcache.msg_heights.retain(|&(s, _), _| s != sid);
        self.tcache.user_heights.retain(|&(s, _), _| s != sid);
        if self.tcache.stream_md.as_ref().is_some_and(|s| s.sid == sid) {
            self.tcache.stream_md = None;
        }
        if self.tcache.find_hits.as_ref().is_some_and(|f| f.0 == sid) {
            self.tcache.find_hits = None;
        }
        self.sidebar.memo.1.remove(&sid);
        self.sidebar.blooms.remove(&sid);
        self.archiving.remove(&sid);
        self.unarchived_at.remove(&sid);
        self.clear_session_subagent_ui(sid);
        if self.new_from.is_some_and(|(s, _)| s == sid) {
            self.new_from = None;
        }
        if self
            .comp
            .head_attached
            .as_ref()
            .is_some_and(|(s, _, _)| *s == sid)
        {
            self.comp.head_attached = None;
        }
    }

    pub(in crate::app) fn clear_session_run_state(&mut self, sid: u64, clear_swarm: bool) {
        if let Some(h) = self.runs.remove(&sid) {
            h.stop();
        }
        if let Some((h, _)) = self.closing.remove(&sid) {
            h.stop();
        }
        self.waiting.remove(&sid);
        self.waiting_held.remove(&sid);
        self.waiting_held_labels.remove(&sid);
        self.queued.remove(&sid);
        self.queue_held.remove(&sid);
        if clear_swarm {
            self.swarm.rings.remove(&sid);
            self.swarm.halted.remove(&sid);
        }
        self.activity.remove(&sid);
        self.stopping.remove(&sid);
        self.compacting.remove(&sid);
        self.non_turn_runs.remove(&sid);
        self.paused.remove(&sid);
        self.asks.remove(&sid);
        self.recover.remove(&sid);
        self.live_tail.remove(&sid);
        self.watch.remove(&sid);
        self.always.retain(|(s, _)| *s != sid);
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_edit_project(
        &mut self,
        id: u64,
        name: &str,
        dir: PathBuf,
        kind: AgentKind,
        model: &str,
        provider: &str,
        autonomy: Autonomy,
    ) {
        let Some(pr) = self.store.project_mut(id) else {
            return;
        };
        let path_changed = pr.path != dir;
        let changed = path_changed || pr.agent != kind;
        let (pid, old) = (pr.id, pr.path.clone());
        pr.name = name.trim().to_string();
        pr.path = dir;
        pr.agent = kind;
        pr.model = model.trim().to_string();
        pr.provider = if pr.model.is_empty() || !pr.agent.is_native() {
            String::new()
        } else {
            provider.trim().to_string()
        };
        pr.autonomy = autonomy.shown_for(kind);
        if changed {
            let swarm_ids: Vec<String> = self
                .swarm
                .engines
                .iter()
                .filter(|(_, e)| e.meta.project_id == pid && !e.meta.stopped)
                .map(|(id, _)| id.clone())
                .collect();
            for swarm_id in swarm_ids {
                self.with_engine(&swarm_id, |e, this| {
                    if !e.meta.stopped {
                        e.stop(this, crate::swarm::engine::Stop::Person);
                    }
                });
            }
            let sids: Vec<u64> = self
                .store
                .sessions
                .iter()
                .filter(|s| s.project_id == pid)
                .map(|s| s.id)
                .collect();
            for &sid in &sids {
                self.clear_session_run_state(sid, true);
            }
            let mut lanes = Vec::new();
            for s in self
                .store
                .sessions
                .iter_mut()
                .filter(|s| s.project_id == pid)
            {
                let s = std::sync::Arc::make_mut(s);
                let sess = s
                    .agent_session
                    .take()
                    .unwrap_or_else(|| format!("__local_{}", s.id));
                let cwd = s
                    .cwd
                    .clone()
                    .filter(|_| s.swarm.is_some() || s.work.is_some())
                    .unwrap_or_else(|| old.clone());
                crate::slim::close_engine(&cwd, &sess);
                s.agent_session_kind = None;
                s.rev = s.rev.wrapping_add(1);
                if path_changed && (s.work.is_some() || s.cwd.is_some()) {
                    lanes.push((s.id, s.swarm.as_ref().map(|l| l.id.clone()), s.work.clone()));
                }
            }
            if path_changed && !lanes.is_empty() {
                let root = self.lanes_root();
                for (sid, swarm_id, work) in lanes {
                    if let Some(w) = work {
                        match swarm_id {
                            None => {
                                let _ = crate::swarm::worktree::remove_under(&old, &root, &w);
                            }
                            Some(id) if crate::app::swarm::safe_id(&id) => {
                                let _ = crate::swarm::worktree::remove(
                                    &old,
                                    &self.swarm.root.join(&id),
                                    &w,
                                );
                            }
                            Some(_) => {}
                        }
                    }
                    self.clear_lane_session(sid);
                }
            }
            for sid in sids {
                self.clear_session_assist(sid);
                self.clear_session_reviews(sid);
                self.clear_session_subagent_ui(sid);
            }
        }
        self.ws.project = None;
        self.mark_dirty();
        self.sync_engine_modes(id);
    }

    pub(in crate::app) fn remove_project_confirmed(&mut self, id: u64) {
        // Para, remove e desaloja primeiro todos os swarms do projeto para não acordar
        // `@coordinator` nem vazar `SharedBoardCache`/`engines` durante a remoção em lote.
        let proj_swarms: Vec<String> = self
            .swarm
            .engines
            .iter()
            .filter(|(_, e)| e.meta.project_id == id)
            .map(|(k, _)| k.clone())
            .collect();
        for sw_id in proj_swarms {
            if let Some(mut e) = self.swarm.engines.remove(&sw_id) {
                if !e.meta.stopped {
                    e.stop(self, crate::swarm::engine::Stop::Person);
                }
                crate::swarm::inprocess::evict_swarm(&e.dir);
            }
        }
        let sids: Vec<u64> = self
            .store
            .sessions
            .iter()
            .filter(|s| s.project_id == id)
            .map(|s| s.id)
            .collect();
        for &s in &sids {
            self.purge_session_runtime(s);
        }
        self.store.remove_project(id);
        self.term.sessions.remove(&id);
        self.term.active.remove(&id);
        self.term.errors.remove(&id);
        self.ws_saved.remove(&id);
        self.project_drafts.remove(&id);
        if (self.view_key == Some(None) && self.view_project == Some(id))
            || matches!(self.view_key, Some(Some(sid)) if sids.contains(&sid))
        {
            self.clear_active_view();
            self.view_project = None;
        }
        if self.ws.project == Some(id) {
            self.ws = WsState::default();
        }
        if self.draft_project == Some(id) {
            self.draft_project = None;
        }
        self.mark_dirty();
    }

    pub(super) fn execute_rewind_turn(
        &mut self,
        sid: u64,
        msg_idx: usize,
        first_seq: u64,
        restore_files: bool,
        error: &mut String,
    ) -> bool {
        if self.busy(sid) || self.closing.contains_key(&sid) {
            *error =
                "Aguarde a execução em andamento terminar antes de voltar o turno.".to_string();
            return false;
        }
        let pulse = self.subagent_pulse(sid);
        if pulse.live > 0 || pulse.paused > 0 {
            *error =
                "Cancele ou aguarde os subagentes ativos desta conversa antes de voltar o turno."
                    .to_string();
            return false;
        }
        let Some((cwd, agent_sid)) = self
            .store
            .session(sid)
            .and_then(|s| Some((self.run_cwd(s)?, s.agent_session.clone()?)))
        else {
            *error = "Sessão do Slim indisponível.".to_string();
            return false;
        };
        let (child_id, draft_prompt, summary) =
            match crate::slim::rewind_turn(&cwd, &agent_sid, first_seq, restore_files) {
                Ok(res) => res,
                Err(err) => {
                    *error = err;
                    return false;
                }
            };
        self.clear_session_run_state(sid, false);
        self.clear_session_subagent_ui(sid);
        if let Some(u) = self.session_ui.get_mut(&sid) {
            u.live_subagent_synced = 0;
            u.live_weighted_synced = 0;
            u.context_notice_dismissed = None;
        }
        let mut cut = msg_idx;
        if let Some(s) = self.store.session_mut(sid) {
            s.agent_session = Some(child_id);
            s.context = (0, 0);
            cut = msg_idx.min(s.messages.len());
            s.messages.truncate(cut);
            s.spend_msg_offset = s.spend_msg_offset.min(cut);
            s.waiting = None;
            s.queued.clear();
            s.rev += 1;
        }
        self.invalidate_msg_caches_from(sid, cut);
        if self.store.selected_session == Some(sid) {
            self.comp.history_idx = None;
            self.comp.history_stash.clear();
        }
        self.composer = draft_prompt;
        self.mark_dirty();
        let msg = if let Some(sum) = summary {
            self.ws.changes.at = None;
            self.ws.tree.all_files_stale = true;
            self.ws.tree.dir_cache.clear();
            self.ws.preview.stamp = None;
            format!(
                "Turno e disco restaurados ({} restaurado(s), {} removido(s)).",
                sum.restored_files.len(),
                sum.removed_files.len()
            )
        } else {
            "Conversa restaurada para o turno selecionado.".to_string()
        };
        self.toast_with(msg, ToastIcon::Ok, None);
        true
    }

    pub(in crate::app) fn settings_ui(&mut self, ui: &mut Ui) -> (bool, Option<Id>) {
        let p = self.theme.palette;
        let mut close = false;
        let height = (ui.ctx().content_rect().height() - 140.0).clamp(420.0, 720.0);
        let narrow = ui.available_width() < SETTINGS_WIDE;
        let pad = theme::SPACE_XXL as i8;
        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let sep_slot = ui.painter().add(egui::Shape::Noop);
        let mut sep_x = 0.0f32;
        let mut active_tab_id = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let left_resp = egui::Frame::new()
                .inner_margin(Margin {
                    left: pad,
                    right: theme::SPACE_L as i8,
                    top: pad,
                    bottom: pad,
                })
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(if narrow {
                            theme::ICON_BUTTON + 2.0 * ROW_PAD
                        } else {
                            190.0
                        });
                        ui.set_min_height(height);
                        let top = ui.cursor().top();
                        ui.horizontal(|ui| {
                            ui.set_min_height(theme::BUTTON_HEIGHT);
                            ui.add_space(ROW_PAD);
                            if !narrow {
                                ui.label(
                                    RichText::new("Configurações")
                                        .font(theme::medium(theme::FS_TITLE)),
                                );
                            }
                        });
                        ui.add_space(theme::SPACE_L);
                        if let Some(n) = ui.input_mut(|i| {
                            SETTINGS_KEYS
                                .iter()
                                .position(|k| i.consume_key(egui::Modifiers::COMMAND, *k))
                        }) {
                            self.dlg.settings_tab = SETTINGS_TABS[n].0;
                        }
                        let slot = ui.painter().add(egui::Shape::Noop);
                        let (mut active, mut focused, mut ids) =
                            (None, None, Vec::with_capacity(SETTINGS_TABS.len()));
                        for (n, (t, g, l)) in SETTINGS_TABS.into_iter().enumerate() {
                            let is_sel = self.dlg.settings_tab == t;
                            let mut r =
                                sidebar_item(ui, g, if narrow { "" } else { l }, &p, is_sel);
                            if narrow {
                                ax_sel(&r, is_sel, l);
                                r = r.on_hover_text(l);
                            }
                            if is_sel {
                                active = Some(r.rect);
                                active_tab_id = Some(r.id);
                            }
                            if r.has_focus() {
                                focused = Some(n);
                                ui.memory_mut(|m| {
                                    m.set_focus_lock_filter(
                                        r.id,
                                        egui::EventFilter {
                                            vertical_arrows: true,
                                            ..Default::default()
                                        },
                                    )
                                });
                            }
                            if r.clicked() {
                                self.dlg.settings_tab = t;
                            }
                            ids.push(r.id);
                        }
                        if let Some(n) = focused {
                            let (up, down) = ui.input_mut(|i| {
                                (
                                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                                )
                            });
                            let next = if up {
                                n.saturating_sub(1)
                            } else if down {
                                (n + 1).min(ids.len() - 1)
                            } else {
                                n
                            };
                            if next != n {
                                self.dlg.settings_tab = SETTINGS_TABS[next].0;
                                ui.memory_mut(|m| m.request_focus(ids[next]));
                            }
                        }
                        if let Some(r) = active {
                            let y = top
                                + ease_to(
                                    ui.ctx(),
                                    Id::unique("settings-tab-marker"),
                                    r.top() - top,
                                    theme::MOTION_MOVE,
                                );
                            let mark = egui::Rect::from_min_size(egui::pos2(r.left(), y), r.size());
                            ui.painter().set(
                                slot,
                                egui::Shape::Vec(theme::raised(mark, theme::ROW_RADIUS, &p)),
                            );
                        }
                    });
                });
            sep_x = left_resp.response.rect.right();
            ui.allocate_exact_size(Vec2::new(1.0, height), Sense::hover());
            egui::Frame::new()
                .inner_margin(Margin::same(pad))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        let now = ui.input(|i| i.time);
                        let since = match self.dlg.settings_shown {
                            Some((tab, since)) if tab == self.dlg.settings_tab => since,
                            Some(_) => now,
                            None => now - PAGE_ANIM_S,
                        };
                        self.dlg.settings_shown = Some((self.dlg.settings_tab, since));
                        let t = if self.store.settings.reduce_motion {
                            1.0
                        } else {
                            anim_progress(ui.ctx(), since, PAGE_ANIM_S)
                        };
                        let area = egui::Rect::from_min_size(
                            ui.cursor().min,
                            Vec2::new(ui.available_width(), height),
                        );
                        set_temp(ui.ctx(), settings_area_id(), area);
                        let out = egui::ScrollArea::vertical()
                            .id_salt(("config", self.dlg.settings_tab as usize))
                            .max_height(height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width() - SCROLL_GUTTER);
                                ui.multiply_opacity(t);
                                ui.add_space((1.0 - t) * PAGE_RISE_PX);
                                self.settings_page(ui);
                                ui.add_space(theme::SPACE_XXL);
                            });
                        scroll_fades_h(ui, &out, p.raised, BIG_FADE);
                    });
                });
        });
        let card = ui.min_rect();
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(
                egui::Rect::from_min_max(card.min, egui::pos2(sep_x, card.bottom())),
                CornerRadius {
                    nw: theme::RADIUS_XL,
                    sw: theme::RADIUS_XL,
                    ne: 0,
                    se: 0,
                },
                p.sidebar,
            ),
        );
        ui.painter().set(
            sep_slot,
            egui::Shape::vline(sep_x + 0.5, card.y_range(), Stroke::new(1.0, p.border)),
        );
        let side = theme::ICON_BUTTON;
        let x = egui::Rect::from_min_size(
            egui::pos2(
                card.right() - theme::SPACE_XXL - SCROLL_GUTTER - side,
                card.top() + theme::SPACE_XXL + (theme::BUTTON_HEIGHT - side) / 2.0,
            ),
            Vec2::splat(side),
        );
        if !narrow {
            let esc = tracked(
                ui.painter(),
                "Esc",
                FontId::proportional(theme::FS_CAPTION),
                p.text2,
                theme::TRACK_SMALL,
            );
            let kw = (esc.size().x + 12.0).max(18.0);
            let kr = egui::Rect::from_min_size(
                egui::pos2(x.left() - 8.0 - kw, x.center().y - 9.0),
                Vec2::new(kw, 18.0),
            );
            key_cap(ui.painter(), kr, "Esc", &p);
        }
        if child_in(ui, x, *ui.layout(), |corner| {
            icon_button(corner, "✕", "Fechar (Esc)", &p).clicked()
        }) {
            close = true;
        }
        (close, active_tab_id)
    }

    /// Paleta rápida (⌘ P): ações do app, sessões recentes e abas de Configurações.
    pub(in crate::app) fn command_palette_ui(
        &mut self,
        ui: &mut Ui,
        query: &mut String,
        focus: &mut bool,
    ) -> (bool, Option<Id>) {
        let p = self.theme.palette;
        let (up, down, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if esc {
            return (true, None);
        }
        let field = menu_search(ui, &p, query, "Buscar ações, sessões ou ajustes…");
        let field_id = field.id;
        if std::mem::take(focus) {
            field.request_focus();
        }
        if field.changed() {
            self.dlg.palette_nav.cursor = Some(0);
        }
        ui.add_space(theme::SPACE_XS);
        menu_rule(ui, &p);
        ui.add_space(theme::SPACE_XS);
        self.dlg.palette_nav.begin(up, down, enter);
        if self.dlg.palette_nav.cursor.is_none() && self.dlg.palette_nav.count > 0 {
            self.dlg.palette_nav.cursor = Some(0);
        }

        #[derive(Clone)]
        enum PalAct {
            NewSession(u64),
            NewLaneSession(u64),
            NewProject,
            ToggleSidebar,
            ToggleWorkspace,
            WsTab(WsTab),
            FindInChat,
            RenameSession(u64),
            TogglePin(u64),
            ToggleArchive(u64),
            CompactSession(u64),
            ContinueSession(u64),
            CycleTheme,
            OpenSettings(SettingsTab),
            SelectSession(u64),
        }

        let mut items: Vec<(&'static str, &'static str, String, String, PalAct)> = Vec::new();
        let mut push =
            |g: &'static str, glyph: &'static str, title: &str, trail: &str, act: PalAct| {
                items.push((g, glyph, title.into(), trail.into(), act));
            };
        if let Some(pid) = self.selected_project_id() {
            push("Ações", "＋", "Nova sessão", "⌘ N", PalAct::NewSession(pid));
            push(
                "Ações",
                "⇄",
                "Nova sessão isolada (worktree)",
                "",
                PalAct::NewLaneSession(pid),
            );
        }
        let sb_t = if self.store.settings.sidebar_collapsed {
            "Mostrar sidebar"
        } else {
            "Esconder sidebar"
        };
        let theme_t = match self.store.settings.theme {
            ThemePref::System => "Alternar tema: Claro",
            ThemePref::Light => "Alternar tema: Escuro",
            ThemePref::Dark => "Alternar tema: Sistema",
        };
        for (glyph, title, trail, act) in [
            ("▣", "Novo projeto", "", PalAct::NewProject),
            ("▯", sb_t, "⌘ B", PalAct::ToggleSidebar),
            ("◐", theme_t, "", PalAct::CycleTheme),
            (
                "spark",
                "Escolher fundo…",
                "",
                PalAct::OpenSettings(SettingsTab::Backdrop),
            ),
        ] {
            push("Ações", glyph, title, trail, act);
        }
        if let Some(sid) = self.store.selected_session
            && let Some(s) = self.store.session(sid)
        {
            let pin_t = if s.pinned {
                "Desafixar sessão"
            } else {
                "Fixar sessão"
            };
            let arch_t = if s.archived {
                "Desarquivar sessão"
            } else {
                "Arquivar sessão"
            };
            let ws_t = if self.store.settings.show_workspace {
                "Esconder painel do projeto"
            } else {
                "Mostrar painel do projeto"
            };
            let mut cur_actions = vec![
                ("⌕", "Buscar na conversa", "⌘ F", PalAct::FindInChat),
                ("✏", "Renomear sessão", "⌘ R", PalAct::RenameSession(sid)),
                ("📌", pin_t, "⌘ ⇧ P", PalAct::TogglePin(sid)),
                ("🗄", arch_t, "⌘ ⇧ A", PalAct::ToggleArchive(sid)),
                (
                    "↗",
                    "Continuar em nova sessão",
                    "",
                    PalAct::ContinueSession(sid),
                ),
                ("◫", ws_t, "⌘ ⌥ B", PalAct::ToggleWorkspace),
                (
                    "📁",
                    "Painel: Arquivos",
                    "⌘ ⇧ 1",
                    PalAct::WsTab(WsTab::Files),
                ),
                ("⇄", "Painel: Diffs", "⌘ ⇧ 2", PalAct::WsTab(WsTab::Changes)),
                (
                    ">_",
                    "Painel: Terminal",
                    "⌘ J",
                    PalAct::WsTab(WsTab::Terminal),
                ),
                (
                    "◇",
                    "Painel: Subagentes",
                    "",
                    PalAct::WsTab(WsTab::Subagents),
                ),
                (
                    "◎",
                    "Painel: Contexto",
                    "⌘ ⇧ 5",
                    PalAct::WsTab(WsTab::Context),
                ),
            ];
            if self.slim_session(sid).is_some() {
                cur_actions.insert(
                    4,
                    (
                        "◇",
                        "Resumir conversa (/compact)",
                        "",
                        PalAct::CompactSession(sid),
                    ),
                );
            }
            for (g, t, k, act) in cur_actions {
                push("Sessão atual", g, t, k, act);
            }
        }
        for (tab, glyph, name) in SETTINGS_TABS {
            items.push((
                "Configurações",
                glyph,
                format!("Configurações: {name}"),
                String::new(),
                PalAct::OpenSettings(tab),
            ));
        }
        let q = query.trim().to_lowercase();
        let mut sessions: Vec<_> = self.store.sessions.iter().filter(|s| !s.archived).collect();
        sessions.sort_by_key(|s| std::cmp::Reverse(s.order_ms()));
        let (group, limit) = if q.is_empty() {
            ("Sessões recentes", 20)
        } else {
            ("Sessões", 50)
        };
        let mut listed = 0;
        for s in sessions {
            if listed == limit {
                break;
            }
            let pname = self
                .store
                .project(s.project_id)
                .map(|pr| pr.name.as_str())
                .unwrap_or("");
            if q.is_empty()
                || fuzzy_score(&s.title, &q).is_some()
                || fuzzy_score(pname, &q).is_some()
            {
                items.push((
                    group,
                    "💬",
                    s.title.clone(),
                    pname.to_string(),
                    PalAct::SelectSession(s.id),
                ));
                listed += 1;
            }
        }

        let filtered: Vec<_> = if q.is_empty() {
            items
        } else {
            let mut scored: Vec<_> = items
                .into_iter()
                .filter_map(|item| {
                    let s1 = fuzzy_score(&item.2, &q);
                    let s2 = fuzzy_score(&item.3, &q);
                    let best = match (s1, s2) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }?;
                    Some((best, item))
                })
                .collect();
            scored.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
            scored.into_iter().map(|(_, item)| item).collect()
        };
        let mut picked: Option<PalAct> = None;
        let out = egui::ScrollArea::vertical()
            .id_salt("command-palette")
            .max_height(340.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if filtered.is_empty() {
                    menu_note(ui, &p, "Nenhum comando encontrado.", theme::ROW_H);
                }
                let mut last_group: Option<&str> = None;
                for (group, glyph, title, trailing, act) in &filtered {
                    if last_group != Some(*group) {
                        if last_group.is_some() {
                            ui.add_space(theme::SPACE_S);
                        }
                        last_group = Some(*group);
                        menu_hdr(ui, &p, group);
                    }
                    let row = MenuRow {
                        lead: Some((*glyph, p.text2)),
                        title,
                        trailing,
                        ..MenuRow::default()
                    };
                    if nav_row(ui, &p, &mut self.dlg.palette_nav, row).0 {
                        picked = Some(act.clone());
                    }
                }
            });
        scroll_fades(ui, &out, p.raised);
        ui.add_space(theme::SPACE_S);
        key_hints_footer(
            ui,
            &p,
            &[("↑ ↓", "navegar"), ("Enter", "abrir"), ("Esc", "fechar")],
        );

        let Some(act) = picked else {
            return (false, Some(field_id));
        };
        match act {
            PalAct::NewSession(pid) => self.new_session_in(pid),
            PalAct::NewLaneSession(pid) => self.create_lane_session(pid),
            PalAct::NewProject => self.open_new_project(),
            PalAct::ToggleSidebar => {
                self.store.settings.sidebar_collapsed = !self.store.settings.sidebar_collapsed;
                self.mark_dirty();
            }
            PalAct::ToggleWorkspace => {
                if self.swarm_panel_shown() {
                    self.swarm.ui.open = false;
                    self.store.settings.show_workspace = false;
                } else {
                    self.store.settings.show_workspace = !self.store.settings.show_workspace;
                }
                self.mark_dirty();
            }
            PalAct::WsTab(tab) => {
                let pid = self.selected_project_id();
                self.open_ws_tab(pid, tab);
            }
            PalAct::FindInChat => {
                let query = self.tcache.find.take().map(|f| f.query).unwrap_or_default();
                self.tcache.find = Some(Find {
                    query,
                    current: 0,
                    total: 0,
                    focus: true,
                    scroll: true,
                });
            }
            PalAct::RenameSession(sid) => self.rename_session(sid),
            PalAct::TogglePin(sid) => self.toggle_pin(sid),
            PalAct::ToggleArchive(sid) => self.toggle_archive(sid),
            PalAct::CompactSession(sid) => {
                if self.runs.contains_key(&sid) {
                    self.command_while_running(sid, COMPACT_COMMAND);
                } else if self.compact(sid, COMPACT_COMMAND.to_string(), String::new()) {
                    self.queue_held.remove(&sid);
                }
            }
            PalAct::ContinueSession(sid) => self.continue_in_new_session(sid),
            PalAct::CycleTheme => {
                self.store.settings.theme = match self.store.settings.theme {
                    ThemePref::System => ThemePref::Light,
                    ThemePref::Light => ThemePref::Dark,
                    ThemePref::Dark => ThemePref::System,
                };
                self.mark_dirty();
            }
            PalAct::OpenSettings(tab) => {
                self.dlg.settings_tab = tab;
                self.open_settings();
            }
            PalAct::SelectSession(id) => self.select_session(id),
        }
        (true, Some(field_id))
    }

    pub(in crate::app) fn draw_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.age() < t.life());
        if self.toasts.is_empty() {
            return;
        }
        let p = self.theme.palette;
        let screen = ctx.content_rect();
        let (right_x, bottom) = match self.comp.tray_rect.or(self.comp.rect) {
            Some(r) => (r.right().min(screen.right() - 16.0), r.top() - 12.0),
            None => (screen.right() - 24.0, screen.bottom() - 96.0),
        };
        let max_toast_w = (screen.width() - 48.0).clamp(240.0, 440.0);
        let reduce = self.store.settings.reduce_motion;
        let (mut act, mut close, mut held) = (None, None, Vec::new());
        self.toast_layers.clear();
        let mut stack = 0.0;
        for (n, t) in self.toasts.iter().enumerate().rev() {
            let (age, life) = (t.age().as_secs_f32(), t.life().as_secs_f32());
            let enter = if reduce {
                1.0
            } else {
                egui::emath::easing::cubic_out((age / 0.22).min(1.0))
            };
            let leave = ((life - age) / 0.4).clamp(0.0, 1.0);
            let alpha = enter * leave;
            let lift = ease_to(
                ctx,
                Id::unique(("toast-y", t.born)),
                stack,
                theme::MOTION_MOVE,
            );
            let (fill, stroke) = match t.icon {
                ToastIcon::Error => (
                    p.raised
                        .lerp_to_gamma(p.danger, if p.dark { 0.10 } else { 0.05 }),
                    p.border.lerp_to_gamma(p.danger, 0.45),
                ),
                ToastIcon::Ok => (p.raised, p.border.lerp_to_gamma(p.success, 0.30)),
                ToastIcon::Info => (p.raised, p.border),
            };
            let area = egui::Area::new(Id::unique(("toast", t.born)))
                .pivot(egui::Align2::RIGHT_BOTTOM)
                .fixed_pos(egui::pos2(right_x, bottom - lift))
                .order(egui::Order::Foreground)
                .interactable(alpha > 0.5)
                .show(ctx, |ui| {
                    ui.multiply_opacity(alpha);
                    announce(ui, Id::unique(("aviso-toast", t.born)), &t.msg);
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0, stroke))
                        .shadow(theme::shadow_float(&p))
                        .corner_radius(CornerRadius::same(theme::MENU_RADIUS))
                        .inner_margin(margin_trbl(12, 8, 6, 6))
                        .show(ui, |ui| {
                            ui.set_max_width(max_toast_w);
                            ui.horizontal(|ui| {
                                ui.set_min_height(theme::ICON_BUTTON);
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (glyph, color) = match t.icon {
                                    ToastIcon::Info => ("ⓘ", p.text2),
                                    ToastIcon::Ok => ("ok", p.success),
                                    ToastIcon::Error => ("alert", p.danger),
                                };
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), glyph, 14.5, color);
                                wrap_label(
                                    ui,
                                    &t.msg,
                                    FontId::proportional(theme::FS_UI),
                                    p.ink,
                                    false,
                                );
                                if let Some((label, a)) = &t.action
                                    && Btn::new(label, Kind::Ghost)
                                        .small()
                                        .height(26.0)
                                        .show(ui, &p)
                                        .clicked()
                                {
                                    act = Some((n, a.clone()));
                                }
                                if icon_button(ui, "✕", "Fechar o aviso", &p).clicked() {
                                    close = Some(n);
                                }
                            });
                        });
                });
            if alpha > 0.5 && area.response.contains_pointer() {
                held.push(n);
            }
            self.toast_layers.push(area.response.layer_id.id);
            let drop = if reduce {
                0.0
            } else {
                (1.0 - enter) * 10.0 + (1.0 - leave) * 6.0
            };
            if drop > 0.0 {
                ctx.transform_layer_shapes(
                    area.response.layer_id,
                    egui::emath::TSTransform::from_translation(Vec2::new(0.0, drop)),
                );
            }
            stack += area.response.rect.height() + 8.0;
        }
        let dt = Duration::from_secs_f32(ctx.input(|i| i.unstable_dt).clamp(0.0, 1.0));
        for n in held {
            self.toasts[n].paused += dt;
        }
        if let Some((n, a)) = act {
            match a {
                ToastAction::Unarchive(id) => self.undo_archive(id),
                ToastAction::RestoreComposer(prev) => {
                    self.composer = prev;
                    focus_composer_at_end(ctx, &self.composer);
                }
                #[cfg(test)]
                ToastAction::RestoreModel {
                    pid,
                    agent,
                    model,
                    provider,
                    effort,
                    active,
                } => {
                    self.restore_model(pid, agent, model, provider, effort, active);
                }
            }
            self.toasts.remove(n);
        } else if let Some(n) = close {
            self.toasts.remove(n);
        }
        let animating = self.toasts.iter().any(|t| {
            let (a, life) = (t.age().as_secs_f32(), t.life().as_secs_f32());
            a < 0.22 || a > life - 0.4
        });
        ctx.request_repaint_after(Duration::from_millis(if animating { 16 } else { 400 }));
    }
}

fn dialog_key_hints(ui: &mut Ui, p: &Palette, error: &str, ready: bool, enter_verb: &str) {
    if !error.is_empty() {
        return;
    }
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        if ready {
            key_hints_row(ui, p, &[("Enter", enter_verb), ("Esc", "cancela")], 12.0);
        } else {
            key_hint(ui, "Esc", "cancela", p);
        }
    });
}

fn confirm_dlg(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    plate_info: Option<(&str, &str)>,
    lose: &str,
    keep_txt: &str,
    danger: &str,
) -> (Option<bool>, Id) {
    ui.label(RichText::new(title).font(theme::medium(theme::FS_TITLE)));
    ui.add_space(theme::SPACE_L);
    if let Some((t, sub)) = plate_info {
        plate(
            ui,
            p,
            32.0,
            true,
            |painter, r| project_tile(painter, r, p),
            t,
            sub,
        );
        ui.add_space(theme::SPACE_L);
    }
    consequence(ui, p, lose, keep_txt);
    ui.add_space(theme::SPACE_XL);
    let mut decision = None;
    let mut cancel_id = Id::NULL;
    button_row(ui, |ui| {
        if Btn::new(danger, Kind::Danger).show(ui, p).clicked() {
            decision = Some(true);
        }
        let cancel = Btn::new("Cancelar", Kind::Secondary).show(ui, p);
        cancel_id = cancel.id;
        if cancel.clicked() {
            decision = Some(false);
        }
        dialog_key_hints(ui, p, "", false, "");
    });
    (decision, cancel_id)
}

/// Quanto um aviso fica na tela; uma falha fica mais, para dar tempo de ler.
pub(in crate::app) const TOAST_LIFE: Duration = Duration::from_secs(6);
pub(in crate::app) const TOAST_ERROR_LIFE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToastIcon {
    Info,
    Ok,
    Error,
}

/// O que o botão de um aviso faz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToastAction {
    Unarchive(u64),
    RestoreComposer(String),
    /// Volta o modelo do projeto e o provedor do Slim de antes da escolha no menu.
    #[cfg(test)]
    RestoreModel {
        pid: u64,
        agent: AgentKind,
        model: String,
        provider: String,
        effort: String,
        active: Option<slim_tui::api::LoginProvider>,
    },
}

pub(in crate::app) struct Toast {
    pub(in crate::app) msg: String,
    /// Quando entrou (também o nome dele na tela).
    pub(in crate::app) born: Instant,
    /// Quanto tempo ficou parado com o mouse em cima (não conta para sumir).
    pub(in crate::app) paused: Duration,
    pub(in crate::app) icon: ToastIcon,
    pub(in crate::app) action: Option<(&'static str, ToastAction)>,
}

impl Toast {
    pub(in crate::app) fn age(&self) -> Duration {
        self.born.elapsed().saturating_sub(self.paused)
    }

    pub(in crate::app) fn life(&self) -> Duration {
        if self.icon == ToastIcon::Error {
            TOAST_ERROR_LIFE
        } else {
            TOAST_LIFE
        }
    }
}
