use super::*;

impl App {
    pub(in crate::app) fn dialogs(&mut self, ctx: &egui::Context) {
        // O fundo escurece ao abrir e clareia ao fechar (em vez de sumir de uma vez).
        // Na seção Fundo das Configurações o véu suaviza para mostrar a prévia ao vivo atrás do diálogo.
        let dim = ctx.animate_bool_with_time(
            Id::unique("dialog-dim"),
            self.dlg.dialog.is_some(),
            MODAL_ANIM_S as f32,
        );
        let preview = ctx.animate_bool_with_time(
            Id::unique("dialog-backdrop-preview"),
            self.backdrop.preview_active,
            theme::MOTION_MOVE,
        );
        if dim > 0.0 {
            let base_alpha = if self.theme.palette.dark {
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
                Color32::from_black_alpha((base_alpha * dim) as u8),
            );
        }
        self.dialog_leaving(ctx);
        let Some(mut dialog) = self.dlg.dialog.take() else {
            self.dlg.since = None;
            self.dlg.folder_pick.clear();
            // O próximo diálogo abre na própria altura, sem deslizar da altura deste.
            eased_height_forget(ctx, Id::unique(DIALOG_HEIGHT_ID));
            return;
        };
        // Surgimento: a janela cresce de 96% a 100% subindo 10 px, em 200 ms.
        let since = *self.dlg.since.get_or_insert_with(|| ctx.input(|i| i.time));
        let t = anim_progress(ctx, since, MODAL_ANIM_S);
        let modal = egui::Modal::new(ids::dialog())
            .backdrop_color(Color32::TRANSPARENT)
            .frame(egui::Frame::NONE);
        let mut keep = true;
        let resp = modal.show(ctx, |ui| {
            ui.multiply_opacity(t);
            keep = self.dialog_card(ui, &mut dialog, DIALOG_HEIGHT_ID);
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
            self.dlg.dialog = Some(dialog);
            return;
        }
        // Fechou, ou outro diálogo abriu por cima (ele ganha a própria entrada): este sai
        // animado, cruzando com o novo.
        if self.dlg.dialog.is_some() {
            self.dlg.since = None;
        }
        if motion(ctx, 1.0) > 0.0 {
            eased_height_forget(ctx, Id::unique(DIALOG_EXIT_HEIGHT_ID));
            self.dlg.exit = Some((dialog, ctx.input(|i| i.time)));
        }
    }

    /// O diálogo que acabou de fechar, encolhendo e sumindo. Desenhado sem receber nada: fora
    /// dos cliques (área não interativa), do teclado (os eventos do quadro ficam de fora) e do
    /// foco (um campo dele que pede foco não tira o foco de quem tem).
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
                self.dialog_card(ui, &mut dialog, DIALOG_EXIT_HEIGHT_ID);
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
    ) -> bool {
        let p = self.theme.palette;
        let mut keep = true;
        let card = egui::Frame::new()
            .fill(p.raised)
            // Nível janela: a sombra grande separa; a borda fica só como fio no escuro.
            .stroke(Stroke::new(
                1.0,
                if p.dark {
                    p.border
                } else {
                    p.border.gamma_multiply(0.5)
                },
            ))
            .corner_radius(CornerRadius::same(theme::RADIUS_XL))
            .shadow(theme::shadow_modal(&p))
            // A paleta é uma lista: margem de menu. Os outros diálogos são formulários.
            .inner_margin(Margin::same(
                if matches!(dialog, Dialog::CommandPalette { .. }) {
                    theme::SPACE_M
                } else {
                    theme::SPACE_XXL
                } as i8,
            ));
        card.show(ui, |ui| {
            eased_height(ui, Id::unique(height), |ui| {
                ui.set_width(match *dialog {
                    // Cabe na janela (com zoom grande ela tem poucos pontos de largura).
                    Dialog::Settings => (ui.ctx().content_rect().width() - 96.0).clamp(480.0, 860.0),
                    Dialog::NewProject { .. } | Dialog::EditProject { .. } | Dialog::CommandPalette { .. } => 520.0,
                    _ => 420.0,
                });
                match dialog {
                    Dialog::NewProject { name, path, agent: kind, autonomy, error } => {
                        let sub = if path.trim().is_empty() { "O agente trabalha direto numa pasta do seu computador.".to_string() } else { agent::short_path(Path::new(path.trim())) };
                        // Sem nome digitado, vale o nome da pasta (mostrado no título e no campo).
                        let from_folder = if path.trim().is_empty() { String::new() } else { store::folder_name(Path::new(path.trim())) };
                        let title = if !name.trim().is_empty() { name.trim().to_string() } else if !from_folder.is_empty() { from_folder.clone() } else { "Novo projeto".to_string() };
                        plate(ui, &p, 40.0, false, |painter, r| project_tile(painter, r, &p), &title, &sub);
                        ui.add_space(theme::SPACE_XL);
                        folder_field(ui, path, &mut self.dlg.folder_pick, &p);
                        let hint = if from_folder.is_empty() { "Fica com o nome da pasta se você não mudar" } else { from_folder.as_str() };
                        field_label(ui, "Nome", &p);
                        text_field(ui, name, hint);
                        self.mode_fields(ui, kind, autonomy);
                        ui.add_space(theme::SPACE_XL);
                        let shown = error.clone();
                        let ready = !path.trim().is_empty();
                        // Enter cria (fora de um campo de várias linhas); Esc fecha pelo próprio diálogo.
                        let enter = ready && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                        footer(ui, &p, &shown, |ui| {
                            let create = Btn::new("Criar projeto", Kind::Primary).enabled(ready).show(ui, &p).on_disabled_hover_text("Escolha a pasta primeiro").clicked();
                            if create || enter {
                                let dir = PathBuf::from(path.trim());
                                if path.trim().is_empty() {
                                    *error = "Escolha a pasta do projeto.".into();
                                } else if !dir.is_dir() {
                                    *error = "Essa pasta não existe.".into();
                                } else {
                                    let n = if name.trim().is_empty() { from_folder.clone() } else { name.clone() };
                                    let (a, au) = (*kind, autonomy.shown_for(*kind));
                                    self.create_project(&n, dir, a, au);
                                    keep = false;
                                }
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                            if shown.is_empty() {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    // "Enter cria" só quando dá para criar (com a pasta escolhida).
                                    if ready {
                                        key_hint(ui, "Enter", "cria", &p);
                                    }
                                    key_hint(ui, "Esc", "cancela", &p);
                                });
                            }
                        });
                    }
                    Dialog::EditProject { id, name, path, agent: kind, model, autonomy, error } => {
                        plate(ui, &p, 40.0, false, |painter, r| project_tile(painter, r, &p), "Editar projeto", &agent::short_path(Path::new(path.trim())));
                        ui.add_space(theme::SPACE_XL);
                        folder_field(ui, path, &mut self.dlg.folder_pick, &p);
                        field_label(ui, "Nome", &p);
                        text_field(ui, name, "Nome do projeto");
                        self.mode_fields(ui, kind, autonomy);
                        field_label(ui, "Modelo", &p);
                        let pick_models: Vec<crate::accounts::Model> = self
                            .accounts
                            .active
                            .or_else(|| crate::accounts::PROVIDERS.iter().map(|m| m.login).find(|pr| self.accounts.is_connected(*pr)))
                            .and_then(|pr| self.accounts.catalog(pr))
                            .map(|c| c.models.clone())
                            .unwrap_or_default();
                        if pick_models.is_empty() {
                            text_field(ui, model, "padrão do agente");
                        } else {
                            ui.horizontal(|ui| {
                                let choose = Btn::new("Escolher", Kind::Secondary).chevron();
                                let w = (ui.available_width() - choose.width(ui, &p) - ui.spacing().item_spacing.x).max(120.0);
                                ui.add(TextEdit::singleline(model).desired_width(w).margin(FIELD_PAD).hint_text("padrão do agente"));
                                let resp = choose.show(ui, &p).on_hover_text("Escolher da lista de modelos conectados");
                                egui::Popup::menu(&resp).show(|ui| {
                                    ui.set_width(theme::MENU_WIDTH);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    if (MenuRow { title: "Modelo padrão", selected: model.trim().is_empty(), ..MenuRow::default() }).show(ui, &p).clicked() {
                                        model.clear();
                                    }
                                    menu_rule(ui, &p);
                                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                        for m in &pick_models {
                                            let title = if m.name.is_empty() { &m.id } else { &m.name };
                                            let ctx_s = crate::accounts::context_label(m.context_tokens);
                                            if (MenuRow { title, trailing: &ctx_s, selected: model.trim() == m.id, ..MenuRow::default() }).show(ui, &p).clicked() {
                                                *model = m.id.clone();
                                            }
                                        }
                                    });
                                });
                            });
                        }
                        ui.add_space(theme::SPACE_XL);
                        let shown = error.clone();
                        let ready = !name.trim().is_empty() && !path.trim().is_empty();
                        let enter = ready && !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
                        footer(ui, &p, &shown, |ui| {
                            if Btn::new("Salvar", Kind::Primary).show(ui, &p).clicked() || enter {
                                let dir = PathBuf::from(path.trim());
                                if name.trim().is_empty() {
                                    *error = "Dê um nome ao projeto.".into();
                                } else if !dir.is_dir() {
                                    *error = "Essa pasta não existe.".into();
                                } else if let Some(pr) = self.store.project_mut(*id) {
                                    let changed = pr.path != dir || pr.agent != *kind;
                                    let (pid, old) = (pr.id, pr.path.clone());
                                    pr.name = name.trim().to_string();
                                    pr.path = dir;
                                    pr.agent = *kind;
                                    pr.model = model.trim().to_string();
                                    pr.autonomy = autonomy.shown_for(*kind);
                                    if changed {
                                        // Pasta ou agente novos: as conversas antigas não continuam no agente,
                                        // e o motor vivo de cada uma (com os jobs dela) fecha, para não seguir
                                        // trabalhando na pasta antiga sem ninguém ver.
                                        for s in self.store.sessions.iter_mut().filter(|s| s.project_id == pid) {
                                            let s = std::sync::Arc::make_mut(s);
                                            if let Some(h) = self.runs.remove(&s.id) {
                                                h.stop();
                                            }
                                            if let Some((h, _)) = self.closing.remove(&s.id) {
                                                h.stop();
                                            }
                                            self.waiting.remove(&s.id);
                                            self.activity.remove(&s.id);
                                            self.stopping.remove(&s.id);
                                            self.paused.remove(&s.id);
                                            self.asks.remove(&s.id);
                                            self.recover.remove(&s.id);
                                            self.live_tail.remove(&s.id);
                                            self.watch.remove(&s.id);
                                            self.always.retain(|(sid, _)| *sid != s.id);
                                            if let Some(sess) = s.agent_session.take() {
                                                let cwd = s.cwd.clone().filter(|_| s.swarm.is_some() || s.work.is_some()).unwrap_or_else(|| old.clone());
                                                crate::slim::close_engine(&cwd, &sess);
                                            }
                                            s.agent_session_kind = None;
                                            s.rev = s.rev.wrapping_add(1);
                                        }
                                    }
                                    self.ws.project = None;
                                    self.mark_dirty();
                                    self.sync_engine_modes(*id);
                                    keep = false;
                                }
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                            if shown.is_empty() {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    if ready {
                                        key_hint(ui, "Enter", "salva", &p);
                                    }
                                    key_hint(ui, "Esc", "cancela", &p);
                                });
                            }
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
                        if std::mem::take(focus) {
                            resp.request_focus();
                        }
                        ui.add_space(theme::SPACE_XL);
                        button_row(ui, |ui| {
                            let enter = ui.input(|i| i.key_pressed(Key::Enter));
                            if (Btn::new("Salvar", Kind::Primary).show(ui, &p).clicked() || enter) && !title.trim().is_empty() {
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
                        });
                    }
                    Dialog::RemoveProject { id } => {
                        let (name, path) = self.store.project(*id).map(|pr| (pr.name.clone(), agent::short_path(&pr.path))).unwrap_or_default();
                        let n = self.store.sessions.iter().filter(|s| s.project_id == *id).count();
                        ui.label(RichText::new("Remover da lista?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(theme::SPACE_L);
                        plate(ui, &p, 32.0, true, |painter, r| project_tile(painter, r, &p), &name, &path);
                        ui.add_space(theme::SPACE_L);
                        let mut lose = match n {
                            0 => "Ele não tem sessões.".to_string(),
                            1 => "A sessão dele some do app.".to_string(),
                            n => format!("As {n} sessões dele somem do app."),
                        };
                        // Os comandos em segundo plano das sessões dele param junto.
                        let jobs: usize = self.store.sessions.iter().filter(|s| s.project_id == *id).map(|s| self.session_jobs(s.id)).sum();
                        if jobs > 0 {
                            lose = format!("{lose} {}", jobs_stop_text(jobs));
                        }
                        consequence(ui, &p, &lose, "A pasta e os arquivos no seu computador não são tocados.");
                        ui.add_space(theme::SPACE_XL);
                        button_row(ui, |ui| {
                            if Btn::new("Remover", Kind::Danger).show(ui, &p).clicked() {
                                let sids: Vec<u64> = self.store.sessions.iter().filter(|s| s.project_id == *id).map(|s| s.id).collect();
                                for &s in &sids {
                                    self.drop_runs(s);
                                    self.swarm_session_deleted(s);
                                    self.clear_session_reviews(s);
                                    self.cleanup_session_lane(s);
                                    self.clear_session_assist(s);
                                }
                                self.store.remove_project(*id);
                                self.term.sessions.remove(id);
                                self.term.active.remove(id);
                                self.term.errors.remove(id);
                                self.ws_saved.remove(id);
                                self.project_drafts.remove(id);
                                if (self.view_key == Some(None) && self.view_project == Some(*id))
                                    || matches!(self.view_key, Some(Some(sid)) if sids.contains(&sid))
                                {
                                    self.composer.clear();
                                    self.comp.attachments.clear();
                                    self.view_key = None;
                                    self.view_project = None;
                                }
                                if self.ws.project == Some(*id) {
                                    self.ws = WsState::default();
                                }
                                if self.draft_project == Some(*id) {
                                    self.draft_project = None;
                                }
                                self.mark_dirty();
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::DeleteSession { id } => {
                        let (title, msgs, pid) = self.store.session(*id).map(|s| (s.title.clone(), s.messages.len(), s.project_id)).unwrap_or_default();
                        let pname = self.store.project(pid).map(|pr| pr.name.clone()).unwrap_or_default();
                        ui.label(RichText::new("Excluir esta sessão?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(theme::SPACE_L);
                        let sub = format!("{pname} · {}", plural(msgs, "mensagem", "mensagens"));
                        plate(ui, &p, 32.0, true, |painter, r| project_tile(painter, r, &p), &title, &sub);
                        ui.add_space(theme::SPACE_L);
                        let mut lose = match self.store.session(*id).and_then(|s| s.swarm.as_ref()).map(|l| l.member == crate::swarm::mentions::COORDINATOR) {
                            Some(true) => "A conversa some deste app e o swarm que ela coordena para.",
                            Some(false) => "A conversa some deste app e o agente sai do swarm (fica como removido).",
                            None => "A conversa some deste app.",
                        }
                        .to_string();
                        // O motor dela fecha junto, com os comandos em segundo plano.
                        let jobs = self.session_jobs(*id);
                        if jobs > 0 {
                            lose = format!("{lose} {}", jobs_stop_text(jobs));
                        }
                        consequence(ui, &p, &lose, "Os arquivos do projeto continuam como estão.");
                        ui.add_space(theme::SPACE_XL);
                        button_row(ui, |ui| {
                            if Btn::new("Excluir", Kind::Danger).show(ui, &p).clicked() {
                                self.drop_runs(*id);
                                // Sessão de um agente de swarm: ele fica como removido no painel.
                                self.swarm_session_deleted(*id);
                                self.clear_session_reviews(*id);
                                self.cleanup_session_lane(*id);
                                self.clear_session_assist(*id);
                                if self.view_key == Some(Some(*id)) {
                                    self.composer.clear();
                                    self.comp.attachments.clear();
                                    self.view_key = None;
                                }
                                self.store.remove_session(*id);
                                self.mark_dirty();
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::RemoveAgent { swarm, name, lose } => {
                        ui.label(RichText::new(format!("Remover @{name} do swarm?")).font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(theme::SPACE_L);
                        consequence(ui, &p, lose, "A conversa dele continua na lista de sessões e o que já entrou na sua pasta fica.");
                        ui.add_space(theme::SPACE_XL);
                        button_row(ui, |ui| {
                            if Btn::new("Remover", Kind::Danger).show(ui, &p).clicked() {
                                self.swarm_remove_agent(swarm, name);
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::Settings => {
                        if self.settings_ui(ui) {
                            keep = false;
                        }
                    }
                    Dialog::CommandPalette { query, focus } => {
                        if self.command_palette_ui(ui, query, focus) {
                            keep = false;
                        }
                    }
                    Dialog::CloseApp { jobs } => {
                        ui.label(RichText::new("Fechar o Slim Desktop?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(theme::SPACE_L);
                        consequence(ui, &p, &jobs_stop_text(*jobs), "As conversas ficam salvas e continuam quando o app abrir.");
                        ui.add_space(theme::SPACE_XL);
                        button_row(ui, |ui| {
                            if Btn::new("Fechar mesmo assim", Kind::Danger).show(ui, &p).clicked() {
                                self.close_confirmed = true;
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                keep = false;
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                    Dialog::RewindTurn {
                        sid,
                        msg_idx,
                        first_seq,
                        prompt,
                        has_checkpoint,
                        restore_files,
                        preview,
                        error,
                    } => {
                        ui.label(RichText::new("Voltar para este turno?").font(theme::medium(theme::FS_TITLE)));
                        ui.add_space(theme::SPACE_L);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("\"{}\"", agent::clip(prompt.trim(), 140)))
                                    .size(theme::FS_UI)
                                    .color(p.text2),
                            )
                            .wrap(),
                        );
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
                            let note = if *restore_files {
                                match *preview {
                                    Some((0, 0)) => {
                                        "Nenhum arquivo difere do checkpoint deste turno.".to_string()
                                    }
                                    Some((rest, rem)) => format!(
                                        "{rest} arquivo(s) restaurado(s), {rem} removido(s). Backup automático salvo antes."
                                    ),
                                    None => "Restaura os arquivos do workspace para o início deste turno.".to_string(),
                                }
                            } else {
                                "Somente a conversa volta; os arquivos no disco permanecem intactos.".to_string()
                            };
                            ui.add(egui::Label::new(RichText::new(note).size(theme::FS_SMALL).color(p.text2)).wrap());
                        } else {
                            consequence(
                                ui,
                                &p,
                                "Somente a conversa volta para este ponto e o prompt retorna para o campo.",
                                "Este turno não possui checkpoint de disco.",
                            );
                        }
                        ui.add_space(theme::SPACE_XL);
                        let shown = error.clone();
                        footer(ui, &p, &shown, |ui| {
                            if Btn::new("Voltar", Kind::Primary).show(ui, &p).clicked() {
                                if self.busy(*sid) || self.closing.contains_key(sid) {
                                    *error = "Aguarde a execução em andamento terminar antes de voltar o turno.".to_string();
                                } else {
                                    let info = self
                                        .store
                                        .session(*sid)
                                        .and_then(|s| Some((self.run_cwd(s)?, s.agent_session.clone()?)));
                                    match info {
                                        Some((cwd, agent_sid)) => {
                                            match crate::slim::rewind_turn(&cwd, &agent_sid, *first_seq, *restore_files) {
                                                Ok((child_id, draft_prompt, summary)) => {
                                                    if let Some(h) = self.runs.remove(sid) {
                                                        h.stop();
                                                    }
                                                    if let Some((h, _)) = self.closing.remove(sid) {
                                                        h.stop();
                                                    }
                                                    self.waiting.remove(sid);
                                                    self.activity.remove(sid);
                                                    self.stopping.remove(sid);
                                                    self.paused.remove(sid);
                                                    self.asks.remove(sid);
                                                    self.recover.remove(sid);
                                                    self.live_tail.remove(sid);
                                                    self.watch.remove(sid);
                                                    self.always.retain(|(s, _)| *s != *sid);
                                                    let mut cut = *msg_idx;
                                                    if let Some(s) = self.store.session_mut(*sid) {
                                                        s.agent_session = Some(child_id);
                                                        cut = (*msg_idx).min(s.messages.len());
                                                        s.messages.truncate(cut);
                                                        s.spend_msg_offset = s.spend_msg_offset.min(cut);
                                                        s.rev += 1;
                                                    }
                                                    self.tool_facts.retain(|&(s, idx), _| s != *sid || idx < cut);
                                                    self.codemode_summaries.retain(|&(s, idx), _| s != *sid || idx < cut);
                                                    self.work_group_cache.retain(|&(s, start, len, _, _, _), _| {
                                                        s != *sid || start.saturating_add(len) <= cut
                                                    });
                                                    self.auto_open.retain(|&(s, idx)| s != *sid || idx < cut);
                                                    self.auto_closed.retain(|&(s, idx)| s != *sid || idx < cut);
                                                    self.user_toggled_work.retain(|&(s, idx)| s != *sid || idx < cut);
                                                    self.clear_session_reviews_from(*sid, cut);
                                                    self.tcache.user_heights.retain(|(s, _), _| *s != *sid);
                                                    self.tcache.turn_layout.remove(sid);
                                                    if self.tcache.stream_md.as_ref().is_some_and(|s| s.sid == *sid && s.msg_idx >= cut) {
                                                        self.tcache.stream_md = None;
                                                    }
                                                    self.composer = draft_prompt;
                                                    self.mark_dirty();
                                                    if let Some(sum) = summary {
                                                        self.ws.changes.at = None;
                                                        self.ws.tree.all_files_stale = true;
                                                        self.ws.tree.dir_cache.clear();
                                                        self.ws.preview.stamp = None;
                                                        self.toast_with(
                                                            format!(
                                                                "Turno e disco restaurados ({} restaurado(s), {} removido(s)).",
                                                                sum.restored_files.len(),
                                                                sum.removed_files.len()
                                                            ),
                                                            ToastIcon::Ok,
                                                            None,
                                                        );
                                                    } else {
                                                        self.toast_with(
                                                            "Conversa restaurada para o turno selecionado.",
                                                            ToastIcon::Ok,
                                                            None,
                                                        );
                                                    }
                                                    keep = false;
                                                }
                                                Err(err) => *error = err,
                                            }
                                        }
                                        None => *error = "Sessão do Slim indisponível.".to_string(),
                                    }
                                }
                            }
                            if Btn::new("Cancelar", Kind::Secondary).show(ui, &p).clicked() {
                                keep = false;
                            }
                        });
                    }
                }
            });
        });
        keep
    }

    pub(in crate::app) fn settings_ui(&mut self, ui: &mut Ui) -> bool {
        let p = self.theme.palette;
        let mut close = false;
        // A janela cresce com a tela (até 720 px) e as abas longas rolam dentro dela.
        let height = (ui.ctx().content_rect().height() - 140.0).clamp(420.0, 720.0);
        ui.set_min_height(height);
        // Estreita, a coluna das abas fica só com os ícones (o nome vai na dica).
        let narrow = ui.available_width() < SETTINGS_WIDE;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(if narrow {
                    theme::ICON_BUTTON + 2.0 * ROW_PAD
                } else {
                    190.0
                });
                let top = ui.cursor().top();
                // Mesma altura da linha do título da página: os dois títulos na mesma linha.
                ui.horizontal(|ui| {
                    ui.set_min_height(theme::BUTTON_HEIGHT);
                    ui.add_space(ROW_PAD);
                    if !narrow {
                        ui.label(
                            RichText::new("Configurações").font(theme::medium(theme::FS_TITLE)),
                        );
                    }
                });
                ui.add_space(theme::SPACE_L);
                // ⌘1 a ⌘7 pulam direto para uma aba.
                let pick = ui.input_mut(|i| {
                    SETTINGS_KEYS
                        .iter()
                        .position(|k| i.consume_key(egui::Modifiers::COMMAND, *k))
                });
                if let Some(n) = pick {
                    self.dlg.settings_tab = SETTINGS_TABS[n].0;
                }
                let slot = ui.painter().add(egui::Shape::Noop);
                let mut active = None;
                let mut focused = None;
                let mut ids = Vec::with_capacity(SETTINGS_TABS.len());
                for (n, (t, g, l)) in SETTINGS_TABS.into_iter().enumerate() {
                    let mut r = sidebar_item(
                        ui,
                        g,
                        if narrow { "" } else { l },
                        &p,
                        self.dlg.settings_tab == t,
                        false,
                    );
                    if narrow {
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                true,
                                self.dlg.settings_tab == t,
                                l,
                            )
                        });
                        r = r.on_hover_text(l);
                    }
                    if self.dlg.settings_tab == t {
                        active = Some(r.rect);
                    }
                    if r.has_focus() {
                        focused = Some(n);
                        // As setas ficam com a coluna, em vez de o egui pular o foco pela tela.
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
                // Com o foco numa aba, ↑ e ↓ andam pela lista e já abrem a aba.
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
                // Um só fundo de seleção, elevado, que desliza até a aba escolhida.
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
                // Embaixo da coluna: como fechar pelo teclado.
                if !narrow {
                    ui.add_space((height - (ui.cursor().top() - top) - 18.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.add_space(ROW_PAD);
                        key_hint(ui, "Esc", "fecha", &p);
                    });
                }
            });
            ui.add_space(theme::SPACE_L);
            let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, height), Sense::hover());
            ui.painter().rect_filled(sep, CornerRadius::ZERO, p.border);
            ui.add_space(theme::SPACE_XXL);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                // Trocar de aba: a página nova entra subindo e clareando, como as telas do app.
                // Ao abrir as Configurações vale a entrada do próprio diálogo, sem animar duas vezes.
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
                // Onde fica a área que rola (a página da aba lê isso para a barra de seções presa no alto).
                let area = egui::Rect::from_min_size(
                    ui.cursor().min,
                    Vec2::new(ui.available_width(), height),
                );
                ui.data_mut(|d| d.insert_temp(settings_area_id(), area));
                // Cada aba guarda a própria rolagem.
                let out = egui::ScrollArea::vertical()
                    .id_salt(("config", self.dlg.settings_tab as usize))
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        // Folga para a barra de rolagem não encostar nos cartões, e respiro no fim da página.
                        ui.set_max_width(ui.available_width() - SCROLL_GUTTER);
                        ui.multiply_opacity(t);
                        ui.add_space((1.0 - t) * PAGE_RISE_PX);
                        self.settings_page(ui);
                        ui.add_space(theme::SPACE_XXL);
                    });
                scroll_fades_h(ui, &out, p.raised, BIG_FADE);
            });
        });
        // Fechar: o "×" na linha do título da página, encostado na direita dos cartões. O
        // cabeçalho guarda essa coluna (`HEADER_CLOSE_W`), e a ação dele fica à esquerda do ×.
        let card = ui.min_rect();
        let side = theme::ICON_BUTTON;
        let x = egui::Rect::from_min_size(
            egui::pos2(
                card.right() - SCROLL_GUTTER - side,
                card.top() + (theme::BUTTON_HEIGHT - side) / 2.0,
            ),
            Vec2::splat(side),
        );
        let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(x));
        if icon_button(&mut corner, "✕", "Fechar (Esc)", &p).clicked() {
            close = true;
        }
        close
    }

    /// Paleta rápida (⌘ P): ações do app, sessões recentes e abas de Configurações.
    pub(in crate::app) fn command_palette_ui(
        &mut self,
        ui: &mut Ui,
        query: &mut String,
        focus: &mut bool,
    ) -> bool {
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
            return true;
        }
        let field = menu_search(ui, &p, query, "Buscar ações, sessões ou ajustes…");
        if std::mem::take(focus) {
            field.request_focus();
        }
        if field.changed() {
            self.dlg.palette_nav.cursor = Some(0);
        }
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
            CycleTheme,
            OpenSettings(SettingsTab),
            SelectSession(u64),
        }

        let mut items: Vec<(&'static str, &'static str, String, String, PalAct)> = Vec::new();
        if let Some(pid) = self.selected_project_id() {
            items.push((
                "Ações",
                "＋",
                "Nova sessão".into(),
                "⌘ N".into(),
                PalAct::NewSession(pid),
            ));
            items.push((
                "Ações",
                "⇄",
                "Nova sessão isolada (worktree)".into(),
                String::new(),
                PalAct::NewLaneSession(pid),
            ));
        }
        items.push((
            "Ações",
            "▣",
            "Novo projeto".into(),
            String::new(),
            PalAct::NewProject,
        ));
        items.push((
            "Ações",
            "▯",
            if self.store.settings.sidebar_collapsed {
                "Mostrar sidebar".into()
            } else {
                "Esconder sidebar".into()
            },
            "⌘ B".into(),
            PalAct::ToggleSidebar,
        ));
        let next_theme = match self.store.settings.theme {
            ThemePref::System => "Alternar tema: Claro",
            ThemePref::Light => "Alternar tema: Escuro",
            ThemePref::Dark => "Alternar tema: Sistema",
        };
        items.push((
            "Ações",
            "◐",
            next_theme.into(),
            String::new(),
            PalAct::CycleTheme,
        ));
        items.push((
            "Ações",
            "spark",
            "Escolher fundo…".into(),
            String::new(),
            PalAct::OpenSettings(SettingsTab::Backdrop),
        ));
        if let Some(sid) = self.store.selected_session
            && let Some(s) = self.store.session(sid)
        {
            items.push((
                "Sessão atual",
                "⌕",
                "Buscar na conversa".into(),
                "⌘ F".into(),
                PalAct::FindInChat,
            ));
            items.push((
                "Sessão atual",
                "✏",
                "Renomear sessão".into(),
                "⌘ R".into(),
                PalAct::RenameSession(sid),
            ));
            items.push((
                "Sessão atual",
                "📌",
                if s.pinned {
                    "Desafixar sessão".into()
                } else {
                    "Fixar sessão".into()
                },
                "⌘ ⇧ P".into(),
                PalAct::TogglePin(sid),
            ));
            items.push((
                "Sessão atual",
                "🗄",
                if s.archived {
                    "Desarquivar sessão".into()
                } else {
                    "Arquivar sessão".into()
                },
                "⌘ ⇧ A".into(),
                PalAct::ToggleArchive(sid),
            ));
            items.push((
                "Sessão atual",
                "◫",
                if self.store.settings.show_workspace {
                    "Esconder painel do projeto".into()
                } else {
                    "Mostrar painel do projeto".into()
                },
                "⌘ ⌥ B".into(),
                PalAct::ToggleWorkspace,
            ));
            items.push((
                "Sessão atual",
                "📁",
                "Painel: Arquivos".into(),
                "⌘ ⇧ 1".into(),
                PalAct::WsTab(WsTab::Files),
            ));
            items.push((
                "Sessão atual",
                "⇄",
                "Painel: Mudanças".into(),
                "⌘ ⇧ 2".into(),
                PalAct::WsTab(WsTab::Changes),
            ));
            items.push((
                "Sessão atual",
                ">_",
                "Painel: Terminal".into(),
                "⌘ J".into(),
                PalAct::WsTab(WsTab::Terminal),
            ));
            items.push((
                "Sessão atual",
                "◎",
                "Painel: Contexto".into(),
                "⌘ ⇧ 5".into(),
                PalAct::WsTab(WsTab::Context),
            ));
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
        // Sem texto, as 20 mais recentes. Com texto, a busca passa por todas as sessões (antes só
        // achava as que já estavam entre as 20) e mostra as mais recentes que batem.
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
                || s.title.to_lowercase().contains(&q)
                || pname.to_lowercase().contains(&q)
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

        let filtered: Vec<_> = items
            .into_iter()
            .filter(|(_, _, title, sub, _)| {
                q.is_empty() || title.to_lowercase().contains(&q) || sub.to_lowercase().contains(&q)
            })
            .collect();

        let mut picked: Option<PalAct> = None;
        let out = egui::ScrollArea::vertical()
            .id_salt("command-palette")
            .max_height(340.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if filtered.is_empty() {
                    ui.horizontal(|ui| {
                        ui.set_height(theme::ROW_H);
                        ui.add_space(MENU_PAD);
                        ui.label(
                            RichText::new("Nenhum comando encontrado.")
                                .size(theme::FS_SMALL)
                                .color(p.text2),
                        );
                    });
                }
                let mut last_group: Option<&str> = None;
                for (group, glyph, title, trailing, act) in &filtered {
                    if last_group != Some(*group) {
                        if last_group.is_some() {
                            ui.add_space(theme::SPACE_S);
                        }
                        last_group = Some(*group);
                        ui.horizontal(|ui| {
                            ui.add_space(MENU_PAD);
                            ui.label(RichText::new(*group).size(theme::FS_CAPTION).color(p.text3));
                        });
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
        ui.add_space(theme::SPACE_XS);
        menu_rule(ui, &p);
        menu_footer(ui, |ui| {
            key_hint(ui, "↑ ↓", "navegar", &p);
            ui.add_space(theme::SPACE_M);
            key_hint(ui, "Enter", "abrir", &p);
            ui.add_space(theme::SPACE_M);
            key_hint(ui, "Esc", "fechar", &p);
        });

        let Some(act) = picked else { return false };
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
                self.swarm.ui.open = false;
                self.store.settings.show_workspace = true;
                self.ws.tab = Some(tab);
                if tab == WsTab::Terminal {
                    self.ws.focus_term = true;
                }
                if tab == WsTab::Changes {
                    self.ws.changes.at = None;
                }
                self.mark_dirty();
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
        true
    }

    pub(in crate::app) fn draw_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.age() < t.life());
        if self.toasts.is_empty() {
            return;
        }
        let p = self.theme.palette;
        // Logo acima do campo de mensagem, encostados na borda direita dele: empilhados, todos
        // terminam na mesma vertical (centrados, larguras diferentes formavam uma escada).
        let screen = ctx.content_rect();
        let (right_x, bottom) = match self.comp.rect {
            Some(r) => (r.right(), r.top() - 12.0),
            None => (screen.right() - 24.0, screen.bottom() - 96.0),
        };
        let reduce = self.store.settings.reduce_motion;
        let (mut act, mut close, mut held) = (None, None, Vec::new());
        // Cada aviso numa área própria, centrada no mesmo eixo, do mais novo (embaixo) para os
        // mais antigos; cada um desliza até o lugar dele na pilha quando outro entra ou sai.
        self.toast_layers.clear();
        let mut stack = 0.0;
        for (n, t) in self.toasts.iter().enumerate().rev() {
            // Entra subindo 10 px em 220 ms; sai descendo 6 px e clareando nos últimos 400 ms.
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
            let area = egui::Area::new(Id::unique(("toast", t.born)))
                .pivot(egui::Align2::RIGHT_BOTTOM)
                .fixed_pos(egui::pos2(right_x, bottom - lift))
                .order(egui::Order::Foreground)
                .interactable(alpha > 0.5)
                .show(ctx, |ui| {
                    ui.multiply_opacity(alpha);
                    announce(ui, Id::unique(("aviso-toast", t.born)), &t.msg);
                    egui::Frame::new()
                        .fill(p.raised)
                        .stroke(Stroke::new(1.0, p.border))
                        .shadow(theme::shadow_float(&p))
                        .corner_radius(CornerRadius::same(theme::MENU_RADIUS))
                        .inner_margin(Margin {
                            left: 12,
                            right: 8,
                            top: 8,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.set_max_width(440.0);
                            ui.horizontal(|ui| {
                                ui.set_min_height(26.0);
                                ui.spacing_mut().item_spacing.x = 8.0;
                                // Só o erro leva cor; informação e confirmação ficam em cinza.
                                let (glyph, color) = match t.icon {
                                    ToastIcon::Info => ("ⓘ", p.text2),
                                    ToastIcon::Ok => ("ok", p.text2),
                                    ToastIcon::Error => ("alert", p.danger),
                                };
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), glyph, 14.5, color);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&t.msg).color(p.ink).size(theme::FS_UI),
                                    )
                                    .wrap(),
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
            // Com o mouse em cima, o aviso não corre para sumir.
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
        // O tempo real desde o quadro anterior (com o mouse parado, os quadros vêm a cada 400 ms).
        let dt = Duration::from_secs_f32(ctx.input(|i| i.unstable_dt).clamp(0.0, 1.0));
        for n in held {
            self.toasts[n].paused += dt;
        }
        if let Some((n, a)) = act {
            match a {
                ToastAction::Unarchive(id) => self.undo_archive(id),
                ToastAction::RestoreModel {
                    pid,
                    agent,
                    model,
                    provider,
                    effort,
                    active,
                } => self.restore_model(pid, agent, model, provider, effort, active),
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
    /// Volta o modelo do projeto e o provedor do Slim de antes da escolha no menu.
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
