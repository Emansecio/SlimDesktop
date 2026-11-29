use super::*;

impl App {
    pub(in crate::app) fn workspace_panel(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.drawn.workspace = true;
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        let Some(proj) = self.store.project(pid).cloned() else {
            return;
        };
        self.switch_ws_project(pid);
        let ws_dir = self.active_workspace_dir(&proj);
        if self.ws.dir.as_ref() != Some(&ws_dir) {
            let switching = self.ws.dir.is_some();
            self.ws.dir = Some(ws_dir.clone());
            self.ws.tree.dir_cache.clear();
            self.ws.tree.all_files = None;
            self.ws.tree.all_files_rx.clear();
            self.ws.tree.all_files_stale = false;
            self.ws.tree.hits = None;
            self.ws.changes.changes = None;
            self.ws.changes.changed.clear();
            self.ws.changes.changed_dirs.clear();
            self.ws.changes.at = None;
            self.ws.changes.loaded = false;
            self.ws.changes.rx.clear();
            self.ws.diff.file = None;
            self.ws.diff.diff = Ok(workspace::Diff::default());
            self.ws.diff.rx.clear();
            if switching {
                self.ws.preview.file = None;
                self.ws.preview.reload_at = None;
            }
            self.ws.changes.discard_confirm = None;
            self.ws.index.wake = None;
            self.ws.index.daemon = slim_core::project_index::for_workspace(&ws_dir).ok();
            self.ws.index.fs_epoch = self.ws.index.daemon.as_ref().map_or(0, |d| d.fs_epoch());
            self.ws.index.git_epoch = 0;
            if let Some(daemon) = &self.ws.index.daemon {
                let repaint_ctx = ui.ctx().clone();
                self.ws.index.wake =
                    Some(daemon.register_wake_hook(std::sync::Arc::new(move || {
                        repaint_ctx.request_repaint();
                    })));
            }
        }
        // Invalidação dirigida por FSEvents: se `fs_epoch` avançou no daemon, limpa o cache da árvore
        // sem precisar de polling nem de `ws_mutated` manual.
        if let Some(daemon) = &self.ws.index.daemon {
            let fs_epoch = daemon.fs_epoch();
            if fs_epoch != self.ws.index.fs_epoch {
                self.ws.index.fs_epoch = fs_epoch;
                self.ws.tree.dir_cache.clear();
                self.ws.tree.all_files_stale = true;
                self.ws.preview.reload_at = None;
            }
        }
        // A aba dos subagentes só existe enquanto a conversa aberta tem algum (ou está escolhida).
        let sub_n = self
            .store
            .selected_session
            .and_then(|sid| self.with_session_subagents(sid, <[_]>::len))
            .unwrap_or(0);
        let mut tabs = WS_TABS.to_vec();
        if sub_n > 0 || self.ws.tab == Some(WsTab::Subagents) {
            tabs.push(WsTab::Subagents);
        }
        let tab = self
            .ws
            .tab
            .filter(|t| tabs.contains(t))
            .unwrap_or(WsTab::Files);
        // O git é lido em todas as abas: a árvore marca os arquivos mudados e a aba mostra quantos.
        if self.fs_kind(&ws_dir) == FsKind::Dir {
            self.poll_changes(ui.ctx(), &proj);
        }
        // Topo a 10 px: as abas (28 px) ficam na mesma altura do título da conversa ao lado.
        egui::Frame::new().inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 10 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                // "Mudanças" mostra quantas já foram lidas, num número cinza à parte.
                let changes = self.ws.changes.changes.as_ref().map_or(0, |c| c.len());
                let count = |tab: WsTab| match tab {
                    WsTab::Changes if changes > 0 => format!("\t{changes}"),
                    WsTab::Subagents if sub_n > 0 => format!("\t{sub_n}"),
                    _ => String::new(),
                };
                let names: Vec<&str> = tabs.iter().map(|t| t.label()).collect();
                let counts: Vec<String> = tabs.iter().map(|t| count(*t)).collect();
                let full: Vec<std::borrow::Cow<str>> = names.iter().zip(&counts).map(|(name, n)| if n.is_empty() { (*name).into() } else { format!("{name}{n}").into() }).collect();
                let labeled: Vec<(&str, Option<(&str, Color32)>)> = full.iter().map(|l| (l.as_ref(), None)).collect();
                let now = tabs.iter().position(|t| *t == tab).unwrap_or(0);
                let has_swarm = self.store.selected_session.is_some_and(|sid| self.swarm_of(sid).is_some());
                let extra_right = if has_swarm { 82.0 } else { 0.0 };
                // Reserva espaço para os dois botões de ícone à direita (↻ e ✕) para as abas
                // nunca encavalarem neles.
                let room = ui.available_width() - (theme::ICON_BUTTON * 2.0 + 24.0 + extra_right);
                let fit = seg_fit_width(ui, &labeled);
                // Sem largura para os nomes, cada aba fica só com o ícone (e o contador): o nome vai na dica.
                let picked = if fit <= room {
                    segmented_sized(ui, &p, Id::unique("ws-tabs"), Vec2::new(fit, WS_TABS_H), &labeled, &[], now)
                } else {
                    let icons: Vec<(&str, Option<(&str, Color32)>)> = tabs.iter().zip(&counts).map(|(t, n)| (n.as_str(), Some((t.icon(), p.text2)))).collect();
                    let w = seg_fit_width(ui, &icons).min(room.max(0.0));
                    segmented_sized(ui, &p, Id::unique("ws-tabs"), Vec2::new(w, WS_TABS_H), &icons, &names, now)
                };
                if let Some(k) = picked {
                    self.ws.tab = Some(tabs[k]);
                    match tabs[k] {
                        WsTab::Changes => self.ws.changes.at = None,
                        WsTab::Terminal => self.ws.focus_term = true,
                        WsTab::Files | WsTab::Context | WsTab::Subagents => {}
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "✕", "Fechar o painel do projeto", &p).clicked() {
                        self.store.settings.show_workspace = false;
                        self.mark_dirty();
                    }
                    // Em todas as abas, para o caminho não mudar de lugar nem de corte ao trocar.
                    if icon_button(ui, "↻", "Atualizar arquivos e mudanças", &p).clicked() {
                        self.ws.tree.dir_cache.clear();
                        self.ws.tree.all_files_stale = true;
                        self.ws.changes.at = None;
                        self.ws.preview.reload_at = None;
                    }
                    if has_swarm
                        && Btn::new("Swarm ⇄", Kind::Secondary)
                            .small()
                            .show(ui, &p)
                            .on_hover_text("Voltar para o painel do Swarm")
                            .clicked()
                    {
                        self.swarm.ui.open = true;
                    }
                    // Só mostra o nome da pasta se realmente houver espaço livre entre as abas e ↻;
                    // com truncamento no limite exato para nunca sobrepor a última aba (ex.: Subagentes).
                    let avail = ui.available_width() - 8.0;
                    if avail >= 36.0 {
                        let full = agent::short_path(&ws_dir);
                        let font = FontId::proportional(theme::FS_CAPTION);
                        let shown = elide_path(&full, |t| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x <= avail);
                        ui.allocate_ui_with_layout(Vec2::new(avail, theme::ICON_BUTTON), Layout::right_to_left(Align::Center), |ui| {
                            let r = ui.add(egui::Label::new(RichText::new(&shown).font(font).color(p.text3)).truncate().sense(Sense::click()));
                            if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{full}\nClique para copiar")).clicked() {
                                ui.ctx().copy_text(ws_dir.display().to_string());
                                self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                            }
                        });
                    }
                });
            });
            ui.add_space(theme::SPACE_S);
            if self.fs_kind(&ws_dir) != FsKind::Dir {
                ui.label(RichText::new("A pasta deste projeto não foi encontrada. Edite o projeto e escolha a pasta de novo.").color(p.danger));
                return;
            }
            tab_enter(ui, Id::unique("ws-tabs"), tabs.iter().position(|t| *t == tab).unwrap_or(0), |ui| match tab {
                WsTab::Files => self.files_tab(ui, &proj),
                WsTab::Changes => self.changes_tab(ui, &proj),
                WsTab::Terminal => self.terminal_tab(ui, &proj),
                WsTab::Context => self.context_tab(ui),
                WsTab::Subagents => self.subagents_tab(ui),
            });
        });
    }

    pub(in crate::app) fn poll_project_files(&mut self, ctx: &egui::Context, proj: &Project) {
        if let Some(got) = self.ws.tree.all_files_rx.poll_raw() {
            if let Some(files) = got
                && self.ws.tree.all_files.as_ref() != Some(&files)
            {
                self.ws.tree.all_files = Some(files);
                self.ws.tree.hits = None;
            }
            return;
        }
        if self.ws.tree.all_files_rx.is_busy() {
            return;
        }
        if self.ws.tree.all_files.is_none() || std::mem::take(&mut self.ws.tree.all_files_stale) {
            let dir = self.active_workspace_dir(proj);
            let daemon = self.ws.index.daemon.clone();
            self.ws.tree.all_files_rx.spawn(ctx, move || match daemon {
                Some(d) => d.snapshot_files(FILES_INDEX_MAX).0,
                None => workspace::project_files(&dir, FILES_INDEX_MAX),
            });
        }
    }

    pub(in crate::app) fn files_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
        let ws_dir = self.active_workspace_dir(proj);
        let h = ui.available_height();
        let focus_filter = std::mem::take(&mut self.ws.tree.focus_filter);
        let tree = |this: &mut Self, ui: &mut Ui| {
            ui.horizontal(|ui| {
                let collapse = !this.ws.tree.open_dirs.is_empty() && this.ws.tree.filter.is_empty();
                let mod_w = 26.0 + 4.0;
                let reserve = mod_w
                    + if collapse {
                        theme::ICON_BUTTON + 6.0
                    } else {
                        0.0
                    };
                ui.scope(|ui| {
                    ui.set_width((ui.available_width() - reserve).max(60.0));
                    ws_filter_box(
                        ui,
                        &p,
                        Id::unique("ws-files-filter"),
                        &mut this.ws.tree.filter,
                        "Filtrar arquivos…",
                        focus_filter,
                    );
                });
                let mod_on = this.ws.tree.modified_only;
                let mod_btn = ui.add(
                    egui::Button::new(
                        RichText::new("M")
                            .font(FontId::monospace(theme::MONO_SMALL))
                            .color(if mod_on { p.warning } else { p.text3 }),
                    )
                    .min_size(Vec2::new(26.0, 26.0))
                    .fill(if mod_on {
                        p.warning.gamma_multiply(0.16)
                    } else {
                        p.raised
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if mod_on {
                            p.warning.gamma_multiply(0.55)
                        } else {
                            p.border
                        },
                    ))
                    .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                );
                if mod_btn
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Mostrar apenas arquivos modificados no git")
                    .clicked()
                {
                    this.ws.tree.modified_only = !this.ws.tree.modified_only;
                }
                if collapse && icon_button(ui, "⌃", "Recolher todas as pastas", &p).clicked() {
                    this.ws.tree.open_dirs.clear();
                }
            });
            ui.add_space(theme::SPACE_S);
            let q = this.ws.tree.filter.trim().to_string();
            if !q.is_empty() {
                this.poll_project_files(ui.ctx(), proj);
            }
            let out = egui::ScrollArea::vertical()
                .id_salt("tree")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                    if q.is_empty() {
                        if this.ws.tree.modified_only && this.ws.changes.changed.is_empty() {
                            empty_note(ui, &p, "ok", "Nenhum arquivo modificado no git.");
                        } else {
                            this.tree(ui, &ws_dir, 0);
                        }
                        return;
                    }
                    let Some(files) = &this.ws.tree.all_files else {
                        ui.horizontal(|ui| {
                            spinner_inline(ui, &p);
                            ui.label(
                                RichText::new("Indexando arquivos…")
                                    .size(theme::FS_SMALL)
                                    .color(p.text3),
                            );
                        });
                        return;
                    };
                    // O filtro só roda de novo quando o texto ou a lista mudam (antes: a lista inteira
                    // copiada e filtrada a cada quadro).
                    let hits: std::rc::Rc<[String]> = match &this.ws.tree.hits {
                        Some((hq, h)) if *hq == q => h.clone(),
                        _ => {
                            let h: std::rc::Rc<[String]> =
                                workspace::match_files(files, &q, 120).into();
                            this.ws.tree.hits = Some((q.clone(), h.clone()));
                            h
                        }
                    };
                    let visible_hits: Vec<&String> = hits
                        .iter()
                        .filter(|rel| {
                            !this.ws.tree.modified_only
                                || this.ws.changes.changed.contains_key(&ws_dir.join(rel))
                        })
                        .collect();
                    if visible_hits.is_empty() {
                        empty_note(ui, &p, "⌕", "Nenhum arquivo encontrado.");
                        return;
                    }
                    let mut ctx_act: Option<(PathBuf, String, u8)> = None;
                    for rel in visible_hits {
                        let full = ws_dir.join(rel);
                        let selected = this.ws.preview.file.as_ref() == Some(&full);
                        let change = this.ws.changes.changed.get(&full).cloned();
                        let trail = if change.is_some() { 22.0 } else { 0.0 };
                        let tint = change.as_deref().map(|c| change_mark(c, &p).1);
                        let mut row = list_row_with(
                            ui,
                            &p,
                            0.0,
                            ws_file_lead(rel, &p),
                            rel,
                            Some(&q),
                            true,
                            trail,
                            selected,
                            tint,
                        );
                        if let Some(code) = &change {
                            let (letter, color, what) = change_mark(code, &p);
                            ui.painter().text(
                                row.rect.right_center() - Vec2::new(12.0, 0.0),
                                egui::Align2::CENTER_CENTER,
                                letter,
                                FontId::monospace(theme::MONO_SMALL),
                                color,
                            );
                            row = row.on_hover_text(format!("{rel}\n{what}"));
                        } else {
                            row = row.on_hover_text(rel);
                        }
                        if row.clicked() {
                            this.open_preview(ui.ctx(), &full);
                        }
                        row.context_menu(|ui| {
                            ui.set_width(ACTION_MENU_W);
                            if menu_item(ui, &p, "⧉", "Copiar caminho relativo", "").clicked() {
                                ctx_act = Some((full.clone(), rel.clone(), 1));
                            }
                            if menu_item(ui, &p, "⧉", "Copiar caminho completo", "").clicked() {
                                ctx_act = Some((full.clone(), rel.clone(), 2));
                            }
                            if menu_item(ui, &p, "@", "Mencionar na mensagem", "").clicked() {
                                ctx_act = Some((full.clone(), rel.clone(), 3));
                            }
                            if menu_item(ui, &p, "📂", "Mostrar no Finder", "").clicked() {
                                ctx_act = Some((full.clone(), rel.clone(), 4));
                            }
                        });
                    }
                    if let Some((full, rel, kind)) = ctx_act {
                        match kind {
                            1 => {
                                ui.ctx().copy_text(rel);
                                this.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                            }
                            2 => {
                                ui.ctx().copy_text(full.display().to_string());
                                this.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                            }
                            3 => this.composer.push_str(&format!("@{rel} ")),
                            _ => reveal_in_finder(&full),
                        }
                    }
                });
            scroll_fades(ui, &out, p.sidebar);
        };
        // Painel estreito: a árvore ou o arquivo, um de cada vez (o arquivo tem ← para voltar).
        if ui.available_width() < WS_SPLIT_MIN {
            if self.ws.preview.file.is_some() {
                self.file_view(ui, proj, true)
            } else {
                tree(self, ui)
            }
            return;
        }
        let total = ui.available_width().max(1.0);
        let left_w = (total * self.ws.split_frac).clamp(180.0, (total - 240.0).max(180.0));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(h);
                tree(self, ui);
            });
            ws_split_handle(ui, &p, h, left_w, total, &mut self.ws.split_frac);
            ui.vertical(|ui| {
                ui.set_height(h);
                if self.ws.preview.file.is_some() {
                    self.file_view(ui, proj, false);
                } else {
                    empty_note(ui, &p, "📄", "Escolha um arquivo para ver o conteúdo.");
                }
            });
        });
    }

    pub(in crate::app) fn poll_open_file_reload(&mut self, ctx: &egui::Context) {
        let Some(path) = self.ws.preview.file.clone() else {
            return;
        };
        if let Some((img_gen, decoded_path, bytes, maybe_img)) = self.ws.preview.image_rx.poll()
            && img_gen == self.ws.preview.image_gen
            && decoded_path == path
        {
            if let Some(img) = maybe_img {
                let size = img.size;
                let tex = ctx.load_texture(
                    format!("previa:{}", decoded_path.display()),
                    img,
                    egui::TextureOptions::LINEAR,
                );
                self.ws.preview.image = Some((tex, size));
                self.ws.preview.lines = Ok(Vec::new());
                self.ws.preview.meta = format!("{}×{}, {}", size[0], size[1], fmt_size(bytes));
            } else {
                self.ws.preview.image = None;
                self.ws.preview.lines =
                    Err("Não foi possível exibir esta imagem (formato inválido ou acima do limite).".into());
                self.ws.preview.meta = fmt_size(bytes);
            }
        }
        if let Some(until) = self.ws.preview.highlight_until {
            if Instant::now() < until {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else {
                self.ws.preview.highlight_until = None;
                self.ws.preview.changed_lines.clear();
            }
        }
        if self
            .ws
            .preview
            .reload_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.ws.preview.reload_at = Some(Instant::now());
        let new_stamp = file_stamp_of(&path);
        if new_stamp == self.ws.preview.stamp {
            return;
        }
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            self.ws.preview.stamp = new_stamp;
            self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
            let img_gen = self.ws.preview.image_gen;
            let p_bg = path.clone();
            self.ws.preview.image_rx.spawn(ctx, move || {
                let img = png_full(&p_bg);
                (img_gen, p_bg, bytes, img)
            });
            return;
        }
        let next = workspace::preview_file(&path).map(|t| {
            t.lines()
                .map(|l| l.replace('\t', "    "))
                .collect::<Vec<_>>()
        });
        if let (Ok(old), Ok(new)) = (&self.ws.preview.lines, &next) {
            let changed = diff_changed_lines(old, new);
            if !changed.is_empty() {
                self.ws.preview.changed_lines = changed;
                self.ws.preview.highlight_until = Some(Instant::now() + Duration::from_secs(3));
            }
            if let Some((lo, hi)) = self.ws.preview.sel_range {
                if new.is_empty() || lo >= new.len() {
                    self.ws.preview.sel_range = None;
                    self.ws.preview.sel_anchor = None;
                } else if hi >= new.len() {
                    self.ws.preview.sel_range = Some((lo, new.len() - 1));
                }
            }
        }
        self.ws.preview.meta = match &next {
            Ok(l) if l.len() == 1 => format!("1 linha, {}", fmt_size(bytes)),
            Ok(l) => format!(
                "{} linhas, {}",
                agent::int_br(l.len() as u64),
                fmt_size(bytes)
            ),
            Err(_) => fmt_size(bytes),
        };
        self.ws.preview.lines = next;
        self.ws.preview.stamp = new_stamp;
    }

    /// O arquivo aberto no painel: nome, tamanho, ações e o conteúdo com números de linha (ou imagem PNG).
    /// `back` põe ← antes do nome (painel estreito, onde a árvore some enquanto o arquivo está aberto).
    pub(in crate::app) fn file_view(&mut self, ui: &mut Ui, proj: &Project, back: bool) {
        self.poll_open_file_reload(ui.ctx());
        let p = self.theme.palette;
        let Some(f) = self.ws.preview.file.clone() else {
            return;
        };
        let ws_dir = self.active_workspace_dir(proj);
        let rel = rel_to_workspace(&f, &ws_dir, &proj.path);
        let mut copied = false;
        let is_img = self.ws.preview.image.is_some();
        let esc_back = back
            && self.dlg.dialog.is_none()
            && self.tcache.find.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(Key::Escape));
        ui.horizontal(|ui| {
            if (back && icon_button(ui, "←", "Voltar aos arquivos (Esc)", &p).clicked()) || esc_back
            {
                self.ws.preview.file = None;
                self.ws.preview.image = None;
                self.ws.preview.image_rx.clear();
                self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, "@", "Mencionar na mensagem", &p).clicked() {
                    self.composer.push_str(&format!("@{rel} "));
                }
                if let Ok(lines) = &self.ws.preview.lines
                    && !is_img
                    && icon_button(ui, "⧉", "Copiar arquivo", &p).clicked()
                {
                    ui.ctx().copy_text(lines.join("\n"));
                    copied = true;
                }
                if icon_button(ui, "📂", "Mostrar no Finder", &p).clicked() {
                    reveal_in_finder(&f);
                }
                if !is_img
                    && self.ws.preview.lines.is_ok()
                    && icon_toggle(
                        ui,
                        "☰",
                        if self.ws.code_wrap {
                            "Rolar linhas longas"
                        } else {
                            "Quebrar linhas longas"
                        },
                        &p,
                        self.ws.code_wrap,
                    )
                    .clicked()
                {
                    self.ws.code_wrap = !self.ws.code_wrap;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    path_label(ui, &rel);
                    if !self.ws.preview.meta.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&self.ws.preview.meta)
                                    .size(theme::FS_CAPTION)
                                    .color(p.text3),
                            )
                            .truncate(),
                        );
                    }
                });
            });
        });
        if copied {
            self.toast_with("Arquivo copiado.", ToastIcon::Ok, None);
        }
        if !is_img
            && let Some((lo, hi)) = self.ws.preview.sel_range
            && let Ok(lines) = &self.ws.preview.lines
            && lo <= hi
            && hi < lines.len()
        {
            ui.add_space(theme::SPACE_S);
            let range_lbl = if lo == hi {
                format!("L{}", lo + 1)
            } else {
                format!("L{}–L{}", lo + 1, hi + 1)
            };
            let mention = if lo == hi {
                format!("@{rel}#L{}", lo + 1)
            } else {
                format!("@{rel}#L{}-L{}", lo + 1, hi + 1)
            };
            let mut copy_sel = false;
            let mut clear_sel = false;
            egui::Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.accent.gamma_multiply(0.35)))
                .corner_radius(CornerRadius::same(theme::RADIUS_S))
                .inner_margin(Margin {
                    left: 8,
                    right: 6,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(&range_lbl)
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.accent),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if icon_button(ui, "✕", "Limpar seleção de linhas", &p).clicked() {
                                clear_sel = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("⧉ Copiar")
                                            .size(theme::FS_CAPTION)
                                            .color(p.text2),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                ui.ctx().copy_text(lines[lo..=hi].join("\n"));
                                copy_sel = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("? Explicar")
                                            .size(theme::FS_CAPTION)
                                            .color(p.text2),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if !self.composer.is_empty()
                                    && !self.composer.ends_with(' ')
                                    && !self.composer.ends_with('\n')
                                {
                                    self.composer.push(' ');
                                }
                                self.composer.push_str(&format!("Explique {mention} "));
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(mention.as_str())
                                            .font(FontId::monospace(theme::MONO_SMALL))
                                            .color(p.ink),
                                    )
                                    .fill(p.hover)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Inserir referência cirúrgica na mensagem")
                                .clicked()
                            {
                                if !self.composer.is_empty()
                                    && !self.composer.ends_with(' ')
                                    && !self.composer.ends_with('\n')
                                {
                                    self.composer.push(' ');
                                }
                                self.composer.push_str(&format!("{mention} "));
                            }
                        });
                    });
                });
            if copy_sel {
                self.toast_with("Linhas copiadas.", ToastIcon::Ok, None);
            }
            if clear_sel {
                self.ws.preview.sel_anchor = None;
                self.ws.preview.sel_range = None;
            }
        }
        ui.add_space(theme::SPACE_M);
        if let Some((tex, [iw, ih])) = &self.ws.preview.image {
            let avail = ui.available_size();
            let scale = ((avail.x - 24.0) / *iw as f32)
                .min((avail.y - 24.0) / *ih as f32)
                .clamp(0.05, 1.0);
            let size = Vec2::new(*iw as f32 * scale, *ih as f32 * scale);
            egui::Frame::new()
                .fill(p.code_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.add(
                            egui::Image::new((tex.id(), size))
                                .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                        );
                    });
                });
            return;
        }
        let lang = path_lang(&f);
        let highlight_alpha = self
            .ws
            .preview
            .highlight_until
            .map(|until| {
                (until
                    .saturating_duration_since(Instant::now())
                    .as_secs_f32()
                    / 3.0)
                    .clamp(0.0, 1.0)
            })
            .unwrap_or(0.0);
        let changed_info = (!self.ws.preview.changed_lines.is_empty() && highlight_alpha > 0.0)
            .then_some((&self.ws.preview.changed_lines, highlight_alpha));
        let sel_range = self.ws.preview.sel_range;
        let clicked_line = match &self.ws.preview.lines {
            Ok(lines) => numbered_view(
                ui,
                &p,
                "preview",
                lines,
                lang,
                self.ws.code_wrap,
                changed_info,
                sel_range,
            ),
            Err(note) => {
                empty_note(ui, &p, "📄", note);
                None
            }
        };
        if let Some((idx, shift)) = clicked_line {
            if shift && let Some(anchor) = self.ws.preview.sel_anchor {
                self.ws.preview.sel_range = Some((anchor.min(idx), anchor.max(idx)));
            } else if self.ws.preview.sel_range == Some((idx, idx)) {
                self.ws.preview.sel_anchor = None;
                self.ws.preview.sel_range = None;
            } else {
                self.ws.preview.sel_anchor = Some(idx);
                self.ws.preview.sel_range = Some((idx, idx));
            }
        }
    }

    pub(in crate::app) fn tree(&mut self, ui: &mut Ui, dir: &PathBuf, depth: usize) {
        let p = self.theme.palette;
        if self
            .selected_project_id()
            .and_then(|id| self.store.project(id))
            .is_none()
            || depth > 12
        {
            return;
        }
        if !self.ws.tree.dir_cache.contains_key(dir) {
            let (entries, more) = if let Some(daemon) = &self.ws.index.daemon {
                match daemon.list_dir(dir) {
                    Ok(children) => {
                        let total = children.len();
                        let cap = workspace::MAX_ENTRIES_PER_DIR;
                        let list: Vec<Entry> = children
                            .iter()
                            .take(cap)
                            .map(|c| Entry {
                                name: c.name.clone(),
                                path: c.path.clone(),
                                is_dir: c.is_dir,
                            })
                            .collect();
                        (list, total.saturating_sub(cap))
                    }
                    Err(_) => workspace::list_dir_counted(dir).unwrap_or_default(),
                }
            } else {
                workspace::list_dir_counted(dir).unwrap_or_default()
            };
            self.ws
                .tree
                .dir_cache
                .insert(dir.clone(), (entries.into(), more));
        }
        let Some((entries, more)) = self.ws.tree.dir_cache.get(dir).cloned() else {
            return;
        };
        let mut ctx_act: Option<(PathBuf, u8)> = None;
        for e in entries.iter() {
            if self.ws.tree.modified_only {
                let keep = if e.is_dir {
                    self.ws.changes.changed_dirs.contains(&e.path)
                } else {
                    self.ws.changes.changed.contains_key(&e.path)
                };
                if !keep {
                    continue;
                }
            }
            // Só pastas ficam em `open_dirs`.
            let open = e.is_dir && self.ws.tree.open_dirs.contains(&e.path);
            let selected = self.ws.preview.file.as_ref() == Some(&e.path);
            // Fora da área visível (e sem filhos à vista para desenhar): a linha só ocupa o lugar,
            // ainda alcançável pelo teclado e pelo leitor de tela; ícone, marcas do git e cor não
            // são calculados para o que ninguém vê.
            if !open
                && !ui.is_rect_visible(egui::Rect::from_min_size(
                    ui.cursor().min,
                    Vec2::new(ui.available_width(), WS_ROW_H),
                ))
            {
                // (Com o foco do teclado nela, Enter ainda abre.)
                if list_row_with(
                    ui,
                    &p,
                    0.0,
                    Lead::Icon(""),
                    &e.name,
                    None,
                    false,
                    0.0,
                    selected,
                    None,
                )
                .clicked()
                {
                    if e.is_dir {
                        self.ws.tree.open_dirs.insert(e.path.clone());
                    } else {
                        self.open_preview(ui.ctx(), &e.path);
                    }
                }
                continue;
            }
            let indent = depth as f32 * 14.0;
            let has_mark = if e.is_dir {
                self.ws.changes.changed_dirs.contains(&e.path)
            } else {
                self.ws.changes.changed.contains_key(&e.path)
            };
            let trail = if has_mark { 22.0 } else { 0.0 };
            // O arquivo mudado leva o nome na cor da letra do git (âmbar, verde ou vermelho).
            let tint = if e.is_dir {
                None
            } else {
                self.ws
                    .changes
                    .changed
                    .get(&e.path)
                    .map(|c| change_mark(c, &p).1)
            };
            let lead = if e.is_dir {
                Lead::Folder { open }
            } else {
                ws_file_lead(&e.name, &p)
            };
            let mut row = list_row_with(
                ui, &p, indent, lead, &e.name, None, false, trail, selected, tint,
            );
            if e.is_dir {
                // Pasta com algo mudado dentro: um ponto discreto à direita.
                if has_mark {
                    ui.painter().circle_filled(
                        row.rect.right_center() - Vec2::new(12.0, 0.0),
                        2.5,
                        p.text3,
                    );
                    row = row.on_hover_text("Contém alterações");
                }
            } else if let Some(code) = self.ws.changes.changed.get(&e.path) {
                let (letter, color, what) = change_mark(code, &p);
                ui.painter().text(
                    row.rect.right_center() - Vec2::new(12.0, 0.0),
                    egui::Align2::CENTER_CENTER,
                    letter,
                    FontId::monospace(theme::MONO_SMALL),
                    color,
                );
                row = row.on_hover_text(what);
            }
            if row.clicked() {
                if e.is_dir {
                    if open {
                        self.ws.tree.open_dirs.remove(&e.path);
                    } else {
                        self.ws.tree.open_dirs.insert(e.path.clone());
                    }
                } else {
                    self.open_preview(ui.ctx(), &e.path);
                }
            }
            row.context_menu(|ui| {
                ui.set_width(ACTION_MENU_W);
                if menu_item(ui, &p, "⧉", "Copiar caminho relativo", "").clicked() {
                    ctx_act = Some((e.path.clone(), 1));
                }
                if menu_item(ui, &p, "⧉", "Copiar caminho completo", "").clicked() {
                    ctx_act = Some((e.path.clone(), 2));
                }
                if !e.is_dir && menu_item(ui, &p, "@", "Mencionar na mensagem", "").clicked() {
                    ctx_act = Some((e.path.clone(), 3));
                }
                if menu_item(ui, &p, "📂", "Mostrar no Finder", "").clicked() {
                    ctx_act = Some((e.path.clone(), 4));
                }
            });
            if e.is_dir && open {
                // Guia da pasta aberta: um fio da seta dela até o último item de dentro.
                let x = row.rect.left() + 2.0 + indent;
                let from = row.rect.bottom() + 2.0;
                self.tree(ui, &e.path, depth + 1);
                let to = ui.cursor().top() - ui.spacing().item_spacing.y - 4.0;
                if to > from {
                    ui.painter().vline(x, from..=to, Stroke::new(1.0, p.border));
                }
            }
        }
        // A pasta tem mais itens do que a lista mostra: diz quantos, e por onde achá-los.
        if more > 0 {
            ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 14.0 + 38.0);
                ui.label(
                    RichText::new(format!(
                        "… e mais {} (o filtro acima acha todos)",
                        plural(more, "item", "itens")
                    ))
                    .size(theme::FS_CAPTION)
                    .color(p.text3),
                );
            });
        }
        if let Some((path, kind)) = ctx_act {
            let (ws_dir, proj_path) = self
                .selected_project_id()
                .and_then(|id| self.store.project(id))
                .map(|pr| (self.active_workspace_dir(pr), pr.path.clone()))
                .unwrap_or_default();
            let rel = rel_to_workspace(&path, &ws_dir, &proj_path);
            match kind {
                1 => {
                    ui.ctx().copy_text(rel);
                    self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                }
                2 => {
                    ui.ctx().copy_text(path.display().to_string());
                    self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
                }
                3 => self.composer.push_str(&format!("@{rel} ")),
                _ => reveal_in_finder(&path),
            }
        }
    }

    /// Pergunta ao git o que mudou, fora da tela (num repositório grande ele leva segundos), e
    /// de novo a cada 4 s. Quando chega, atualiza as marcas da árvore e relê o diff aberto.
    pub(in crate::app) fn poll_changes(&mut self, ctx: &egui::Context, proj: &Project) {
        let ws_dir = self.active_workspace_dir(proj);
        if let Some((dir, res)) = self.ws.changes.commit_rx.poll() {
            match res {
                Ok(summary) => {
                    if dir == ws_dir {
                        self.ws.changes.commit_msg.clear();
                        self.ws.changes.at = None;
                        self.ws.diff.file = None;
                        self.ws.diff.diff = Ok(workspace::Diff::default());
                        self.ws.tree.dir_cache.clear();
                        self.ws.tree.all_files_stale = true;
                    }
                    self.toast_with(summary, ToastIcon::Ok, None);
                }
                Err(e) => self.toast_error(e),
            }
        }
        if let Some(got) = self.ws.changes.rx.poll_raw() {
            self.ws.changes.loaded = true;
            self.ws.changes.at = Some(Instant::now());
            // Nada mudou desde a última leitura: as marcas e o diff aberto continuam valendo.
            if let Some(found) = got.filter(|f| f.as_ref() != self.ws.changes.changes.as_deref()) {
                let (changed, dirs) = changed_paths(&ws_dir, found.as_deref().unwrap_or_default());
                self.ws.changes.changed = changed;
                self.ws.changes.changed_dirs = dirs;
                self.ws.changes.changes = found.map(std::rc::Rc::new);
                self.ws.tree.all_files_stale = true;
                self.ws.tree.dir_cache.clear();
                if let Some(f) = self.ws.diff.file.clone() {
                    self.load_diff(ctx, proj, f, self.ws.diff.staged);
                }
            }
        } else if !self.ws.changes.rx.is_busy() {
            let watcher_active = self
                .ws
                .index
                .daemon
                .as_ref()
                .is_some_and(|d| d.watcher_active());
            let git_epoch = self
                .ws
                .index
                .daemon
                .as_ref()
                .map_or(0, |d| d.git_dirty_epoch());
            let should_poll = if watcher_active {
                self.ws.changes.at.is_none()
                    || git_epoch != self.ws.index.git_epoch
                    || self
                        .ws
                        .changes
                        .at
                        .is_some_and(|t| t.elapsed() > Duration::from_secs(30))
            } else {
                self.ws
                    .changes
                    .at
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
            };
            if should_poll {
                self.ws.index.git_epoch = git_epoch;
                self.ws
                    .changes
                    .rx
                    .spawn(ctx, move || workspace::git_status(&ws_dir));
            }
        }
    }

    /// Lê o diff de um arquivo fora da tela; o anterior continua à vista até o novo chegar.
    pub(in crate::app) fn load_diff(
        &mut self,
        ctx: &egui::Context,
        proj: &Project,
        file: String,
        staged: bool,
    ) {
        let dir = self.active_workspace_dir(proj);
        self.ws.diff.rx.spawn(ctx, move || {
            let text = workspace::git_diff_mode(&dir, &file, staged);
            (file, staged, workspace::parse_diff(&text).ok_or(text))
        });
    }

    pub(in crate::app) fn open_preview(&mut self, ctx: &egui::Context, path: &Path) {
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        self.ws.preview.stamp = file_stamp_of(path);
        self.ws.preview.reload_at = Some(Instant::now());
        self.ws.preview.changed_lines.clear();
        self.ws.preview.highlight_until = None;
        self.ws.preview.sel_anchor = None;
        self.ws.preview.sel_range = None;
        self.ws.preview.image = None;
        self.ws.preview.image_rx.clear();
        self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            self.ws.preview.lines = Ok(Vec::new());
            self.ws.preview.meta = format!("Carregando imagem ({})…", fmt_size(bytes));
            self.ws.preview.file = Some(path.to_path_buf());
            let img_gen = self.ws.preview.image_gen;
            let p_bg = path.to_path_buf();
            self.ws.preview.image_rx.spawn(ctx, move || {
                let img = png_full(&p_bg);
                (img_gen, p_bg, bytes, img)
            });
            return;
        }
        self.ws.preview.lines = workspace::preview_file(path)
            .map(|t| t.lines().map(|l| l.replace('\t', "    ")).collect());
        self.ws.preview.meta = match &self.ws.preview.lines {
            Ok(l) if l.len() == 1 => format!("1 linha, {}", fmt_size(bytes)),
            Ok(l) => format!(
                "{} linhas, {}",
                agent::int_br(l.len() as u64),
                fmt_size(bytes)
            ),
            Err(_) => fmt_size(bytes),
        };
        self.ws.preview.file = Some(path.to_path_buf());
    }

    pub(in crate::app) fn session_touched_rel_paths(
        &mut self,
        sid: u64,
        proj: &Project,
    ) -> HashSet<String> {
        let edits: Vec<(usize, String, String)> = self
            .store
            .session(sid)
            .map(|s| {
                s.messages
                    .iter()
                    .enumerate()
                    .filter_map(|(k, m)| {
                        let Msg::Tool {
                            name,
                            input,
                            is_error,
                            ..
                        } = m
                        else {
                            return None;
                        };
                        (!*is_error && is_edit_tool(name)).then(|| (k, name.clone(), input.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ws_dir = self.active_workspace_dir(proj);
        let mut out = HashSet::new();
        for (k, name, input) in edits {
            for f in &self.facts(sid, k, &name, &input).files {
                let rel = Path::new(f)
                    .strip_prefix(&ws_dir)
                    .or_else(|_| Path::new(f).strip_prefix(&proj.path))
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| f.trim_start_matches("./").to_string());
                if !rel.is_empty() {
                    out.insert(rel);
                }
            }
        }
        out
    }

    pub(in crate::app) fn changes_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
        if let Some(sid) = self.store.selected_session {
            self.lane_changes_banner(ui, sid, proj);
        }
        let ws_dir = self.active_workspace_dir(proj);
        if let Some((file, staged, diff)) = self.ws.diff.rx.poll()
            && self.ws.diff.file.as_deref() == Some(file.as_str())
            && self.ws.diff.staged == staged
        {
            self.ws.diff.diff = diff;
            self.ws.diff.hunk_idx = 0;
            self.ws.diff.scroll_to_hunk = None;
        }
        if !self.ws.changes.loaded {
            ui.horizontal(|ui| {
                spinner_inline(ui, &p);
                ui.label(RichText::new("Lendo as mudanças…").color(p.text3));
            });
            return;
        }
        let Some(changes) = self.ws.changes.changes.clone() else {
            empty_note(ui, &p, "⇄", "Esta pasta não é um repositório git.");
            return;
        };
        if changes.is_empty() {
            empty_note(ui, &p, "ok", "Nenhuma mudança desde o último commit.");
            return;
        }
        let session_touched = if self.ws.changes.session_only {
            self.store
                .selected_session
                .map(|sid| self.session_touched_rel_paths(sid, proj))
                .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let list = |this: &mut Self, ui: &mut Ui| {
            ui.horizontal(|ui| {
                ui.scope(|ui| {
                    ui.set_width((ui.available_width() - 68.0).max(60.0));
                    ws_filter_box(
                        ui,
                        &p,
                        Id::unique("ws-changes-filter"),
                        &mut this.ws.changes.filter,
                        "Filtrar mudanças…",
                        false,
                    );
                });
                let sess_on = this.ws.changes.session_only;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Sessão")
                                .size(theme::FS_CAPTION)
                                .color(if sess_on { p.accent } else { p.text3 }),
                        )
                        .min_size(Vec2::new(58.0, 26.0))
                        .fill(if sess_on {
                            p.accent.gamma_multiply(0.14)
                        } else {
                            p.raised
                        })
                        .stroke(Stroke::new(
                            1.0,
                            if sess_on {
                                p.accent.gamma_multiply(0.5)
                            } else {
                                p.border
                            },
                        ))
                        .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Mostrar apenas arquivos editados nesta sessão")
                    .clicked()
                {
                    this.ws.changes.session_only = !this.ws.changes.session_only;
                }
            });
            ui.add_space(theme::SPACE_S);
            let q = this.ws.changes.filter.trim().to_lowercase();
            let filtered: Vec<&Change> = changes
                .iter()
                .filter(|c| {
                    (q.is_empty() || c.path.to_lowercase().contains(&q))
                        && (!this.ws.changes.session_only || session_touched.contains(&c.path))
                })
                .collect();
            // O total já está na aba; aqui só o recorte do filtro.
            if !q.is_empty() || this.ws.changes.session_only {
                let count = format!(
                    "{} de {}",
                    filtered.len(),
                    plural(changes.len(), "arquivo alterado", "arquivos alterados")
                );
                ui.label(RichText::new(count).size(theme::FS_SMALL).color(p.text3));
            }
            if filtered.is_empty() {
                empty_note(
                    ui,
                    &p,
                    "⌕",
                    if this.ws.changes.session_only && q.is_empty() {
                        "Nenhum arquivo desta sessão está modificado."
                    } else {
                        "Nenhuma mudança com esse filtro."
                    },
                );
                return;
            }
            let staged_items: Vec<&Change> =
                filtered.iter().copied().filter(|c| c.staged).collect();
            let unstaged_items: Vec<&Change> =
                filtered.iter().copied().filter(|c| c.unstaged).collect();
            let has_staged = !staged_items.is_empty();
            let commit_reserve = if has_staged {
                COMMIT_BAR_H + theme::SPACE_S
            } else {
                0.0
            };
            let stats_font = FontId::monospace(theme::MONO_SMALL);

            #[derive(Clone)]
            enum FileGitAct {
                Stage(String),
                Unstage(String),
                DiscardAsk(String),
                DiscardConfirm(String, bool),
            }
            let mut git_act: Option<FileGitAct> = None;
            let mut pick_diff: Option<(String, bool)> = None;

            let list_h = (ui.available_height() - commit_reserve).max(60.0);
            let out = egui::ScrollArea::vertical()
                .id_salt("changes")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                    let query = (!q.is_empty()).then_some(q.as_str());
                    let focused = ui.memory(|m| m.focused());
                    let mut change_row = |ui: &mut Ui, c: &Change, staged: bool| {
                        let (letter, color, what) = change_mark(&c.code, &p);
                        let sel = this.ws.diff.staged == staged
                            && this.ws.diff.file.as_deref() == Some(c.path.as_str());
                        let confirm = !staged
                            && this.ws.changes.discard_confirm.as_deref() == Some(c.path.as_str());
                        let id = Id::unique(("ws-mudança", staged, c.path.as_str()));
                        let at = egui::Rect::from_min_size(
                            ui.cursor().min,
                            Vec2::new(ui.available_width(), WS_ROW_H),
                        );
                        let visible = ui.is_rect_visible(at);
                        // As ações tomam o lugar das estatísticas só na linha em uso: sob o mouse, com o
                        // foco do teclado numa delas ou com um descarte à espera da confirmação.
                        let active = visible
                            && (confirm
                                || ui.rect_contains_pointer(at)
                                || focused.is_some_and(|f| f == id.with(0) || f == id.with(1)));
                        let ask_w = if confirm {
                            ui.painter()
                                .layout_no_wrap(
                                    DISCARD_ASK.to_owned(),
                                    FontId::proportional(theme::FS_CAPTION),
                                    Color32::PLACEHOLDER,
                                )
                                .size()
                                .x
                                + 2.0 * theme::SPACE_S
                        } else {
                            WS_ROW_H
                        };
                        let stats = c.lines.filter(|_| visible && !active).map(|(a, d)| {
                            (a, d, line_stats_width(ui.painter(), a, d, &stats_font))
                        });
                        let trail = match stats {
                            _ if active && staged => WS_ROW_H,
                            _ if active => WS_ROW_H + ask_w,
                            Some((_, _, w)) => w + theme::SPACE_M,
                            None => 0.0,
                        };
                        let row = list_row_with(
                            ui,
                            &p,
                            0.0,
                            Lead::Code(letter, color),
                            &c.path,
                            query,
                            true,
                            trail,
                            sel,
                            None,
                        );
                        let r = row.rect;
                        if let Some((a, d, w)) = stats {
                            paint_line_stats(
                                ui.painter(),
                                egui::pos2(r.right() - theme::SPACE_M - w, r.center().y),
                                a,
                                d,
                                &stats_font,
                                &p,
                            );
                        }
                        let state = if staged { " (preparado)" } else { "" };
                        if row
                            .on_hover_ui(|ui| {
                                ui.label(format!("{}\n{what}{state}", c.path));
                            })
                            .clicked()
                            && !sel
                        {
                            pick_diff = Some((c.path.clone(), staged));
                        }
                        if !visible {
                            return;
                        }
                        let slot = |right: f32, w: f32| {
                            egui::Rect::from_min_size(
                                egui::pos2(right - w, r.top()),
                                Vec2::new(w, WS_ROW_H),
                            )
                        };
                        if staged {
                            if row_action(
                                ui,
                                &p,
                                slot(r.right(), WS_ROW_H),
                                id.with(0),
                                "−",
                                "Tirar do commit",
                                active,
                            )
                            .clicked()
                            {
                                git_act = Some(FileGitAct::Unstage(c.path.clone()));
                            }
                            return;
                        }
                        let ask = slot(r.right(), ask_w);
                        if row_action(
                            ui,
                            &p,
                            slot(ask.left(), WS_ROW_H),
                            id.with(0),
                            "+",
                            "Preparar para o commit",
                            active,
                        )
                        .clicked()
                        {
                            git_act = Some(FileGitAct::Stage(c.path.clone()));
                        }
                        if confirm {
                            if row_confirm(
                                ui,
                                &p,
                                ask,
                                id.with(1),
                                DISCARD_ASK,
                                "Clique de novo para descartar as mudanças deste arquivo",
                            )
                            .clicked()
                            {
                                git_act =
                                    Some(FileGitAct::DiscardConfirm(c.path.clone(), c.untracked));
                            }
                        } else if row_action(
                            ui,
                            &p,
                            ask,
                            id.with(1),
                            "↩",
                            "Descartar alterações deste arquivo",
                            active,
                        )
                        .clicked()
                        {
                            git_act = Some(FileGitAct::DiscardAsk(c.path.clone()));
                        }
                    };
                    if has_staged {
                        ui.label(
                            RichText::new(format!("Preparadas ({})", staged_items.len()))
                                .size(theme::FS_CAPTION)
                                .color(p.success),
                        );
                        for c in &staged_items {
                            change_row(ui, c, true);
                        }
                        if !unstaged_items.is_empty() {
                            ui.add_space(theme::SPACE_S);
                            ui.label(
                                RichText::new(format!("Alterações ({})", unstaged_items.len()))
                                    .size(theme::FS_CAPTION)
                                    .color(p.text3),
                            );
                        }
                    }
                    for c in &unstaged_items {
                        change_row(ui, c, false);
                    }
                });
            scroll_fades(ui, &out, p.sidebar);

            if let Some((path, staged)) = pick_diff {
                this.ws.diff.diff = Ok(workspace::Diff::default());
                this.ws.diff.file = Some(path.clone());
                this.ws.diff.staged = staged;
                this.ws.changes.discard_confirm = None;
                this.load_diff(ui.ctx(), proj, path, staged);
            }
            if let Some(act) = git_act {
                let res = match act {
                    FileGitAct::Stage(f) => {
                        this.ws.changes.discard_confirm = None;
                        workspace::git_stage_file(&ws_dir, &f).map(|()| None)
                    }
                    FileGitAct::Unstage(f) => {
                        this.ws.changes.discard_confirm = None;
                        workspace::git_unstage_file(&ws_dir, &f).map(|()| None)
                    }
                    FileGitAct::DiscardAsk(f) => {
                        this.ws.changes.discard_confirm = Some(f);
                        Ok(None)
                    }
                    FileGitAct::DiscardConfirm(f, untracked) => {
                        this.ws.changes.discard_confirm = None;
                        workspace::git_discard_file(&ws_dir, &f, untracked)
                            .map(|()| Some(format!("Alterações revertidas em {f}.")))
                    }
                };
                match res {
                    Ok(Some(msg)) => this.toast_with(msg, ToastIcon::Ok, None),
                    Ok(None) => {}
                    Err(e) => this.toast_error(e),
                }
                this.ws.changes.at = None;
                this.ws.tree.dir_cache.clear();
                this.ws.tree.all_files_stale = true;
                this.ws.preview.reload_at = None;
                if let Some(f) = this.ws.diff.file.clone() {
                    this.load_diff(ui.ctx(), proj, f, this.ws.diff.staged);
                }
            }

            if has_staged {
                ui.add_space(theme::SPACE_S);
                // Uma linha só: a mensagem, a sugestão e o commit. O campo é a própria moldura.
                egui::Frame::new()
                    .fill(p.raised)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_S))
                    .inner_margin(Margin {
                        left: 8,
                        right: 4,
                        top: 4,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                            let committing = this.ws.changes.commit_rx.is_busy();
                            let can_commit =
                                !committing && !this.ws.changes.commit_msg.trim().is_empty();
                            let mut do_commit = if committing {
                                spinner_inline(ui, &p);
                                false
                            } else {
                                ui.add_enabled_ui(can_commit, |ui| {
                                    Btn::new("Commit", Kind::Primary)
                                        .small()
                                        .show(ui, &p)
                                        .clicked()
                                })
                                .inner
                            };
                            if this.commit_draft_busy() {
                                spinner_inline(ui, &p);
                            } else if ui
                                .add_enabled_ui(!this.accounts.offline, |ui| {
                                    icon_button(
                                        ui,
                                        "spark",
                                        "Sugerir a mensagem a partir do que está preparado",
                                        &p,
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                this.request_commit_draft(ws_dir.clone());
                            }
                            let edit = ui.add(
                                TextEdit::singleline(&mut this.ws.changes.commit_msg)
                                    .hint_text(
                                        RichText::new("Mensagem do commit…")
                                            .font(FontId::proportional(theme::FS_SMALL))
                                            .color(p.text3),
                                    )
                                    .desired_width(ui.available_width())
                                    .frame(egui::Frame::NONE)
                                    .font(FontId::proportional(theme::FS_SMALL)),
                            );
                            do_commit |= !committing
                                && edit.has_focus()
                                && !this.ws.changes.commit_msg.trim().is_empty()
                                && ui.input_mut(|i| {
                                    i.consume_key(egui::Modifiers::COMMAND, Key::Enter)
                                });
                            if do_commit {
                                let dir = ws_dir.clone();
                                let msg = this.ws.changes.commit_msg.clone();
                                this.ws.changes.commit_rx.spawn(ui.ctx(), move || {
                                    let res = workspace::git_commit(&dir, &msg);
                                    (dir, res)
                                });
                            }
                        });
                    });
            }
        };
        // Painel estreito: a lista ou o diff, um de cada vez (o diff tem ← para voltar).
        if ui.available_width() < WS_SPLIT_MIN {
            if self.ws.diff.file.is_some() {
                self.diff_pane(ui, proj, true)
            } else {
                list(self, ui)
            }
            return;
        }
        let h = ui.available_height();
        let total = ui.available_width().max(1.0);
        let left_w = (total * self.ws.split_frac).clamp(180.0, (total - 240.0).max(180.0));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.set_height(h);
                list(self, ui);
            });
            ws_split_handle(ui, &p, h, left_w, total, &mut self.ws.split_frac);
            ui.vertical(|ui| {
                ui.set_height(h);
                if self.ws.diff.file.is_some() {
                    self.diff_pane(ui, proj, false);
                } else {
                    empty_note(ui, &p, "⇄", "Escolha um arquivo para ver o que mudou.");
                }
            });
        });
    }

    /// O diff do arquivo escolhido: nome, quanto mudou, ações e as linhas. `back` põe ← antes do nome.
    pub(in crate::app) fn diff_pane(&mut self, ui: &mut Ui, proj: &Project, back: bool) {
        let p = self.theme.palette;
        let Some(file) = self.ws.diff.file.clone() else {
            return;
        };
        let ws_dir = self.active_workspace_dir(proj);
        let full = ws_dir.join(&file);
        let staged = self.ws.diff.staged;
        let hunk_indices: Vec<usize> = match &self.ws.diff.diff {
            Ok(d) => d
                .lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| (l.kind == workspace::DiffKind::Hunk).then_some(i))
                .collect(),
            Err(_) => Vec::new(),
        };
        let mut copied = false;
        let mut open_in_files = false;
        let esc_back = back
            && self.dlg.dialog.is_none()
            && self.tcache.find.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(Key::Escape));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_S;
            if (back && icon_button(ui, "←", "Voltar às mudanças (Esc)", &p).clicked()) || esc_back
            {
                self.ws.diff.file = None;
                self.ws.diff.diff = Ok(workspace::Diff::default());
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_XXS;
                // Fica à vista o que se usa a cada bloco (↑ ↓); o resto mora no "⋯".
                let dots = icon_button(ui, "⋯", "Mais opções", &p);
                egui::Popup::menu(&dots).show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    if menu_item(
                        ui,
                        &p,
                        "☰",
                        if self.ws.code_wrap {
                            "Rolar linhas longas"
                        } else {
                            "Quebrar linhas longas"
                        },
                        "",
                    )
                    .clicked()
                    {
                        self.ws.code_wrap = !self.ws.code_wrap;
                    }
                    let kind = self.fs_kind(&full);
                    if kind == FsKind::File
                        && menu_item(ui, &p, "📄", "Abrir arquivo inteiro", "").clicked()
                    {
                        open_in_files = true;
                    }
                    if kind != FsKind::Missing
                        && menu_item(ui, &p, "📂", "Mostrar no Finder", "").clicked()
                    {
                        reveal_in_finder(&full);
                    }
                    if let Ok(d) = &self.ws.diff.diff
                        && !d.lines.is_empty()
                        && menu_item(ui, &p, "⧉", "Copiar diff", "").clicked()
                    {
                        let out: String = d
                            .lines
                            .iter()
                            .map(|l| match l.kind {
                                workspace::DiffKind::Add => format!("+{}", l.text),
                                workspace::DiffKind::Del => format!("-{}", l.text),
                                workspace::DiffKind::Hunk => format!("@@ {} @@", l.text),
                                workspace::DiffKind::Same => format!(" {}", l.text),
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(out);
                        copied = true;
                    }
                    if menu_item(ui, &p, "@", "Mencionar na mensagem", "").clicked() {
                        self.composer.push_str(&format!("@{file} "));
                    }
                });
                if !hunk_indices.is_empty() {
                    if self.ws.diff.hunk_idx >= hunk_indices.len() {
                        self.ws.diff.hunk_idx = 0;
                    }
                    if icon_button(ui, "↓", "Próximo bloco alterado", &p).clicked() {
                        self.ws.diff.hunk_idx = (self.ws.diff.hunk_idx + 1) % hunk_indices.len();
                        self.ws.diff.scroll_to_hunk = Some(hunk_indices[self.ws.diff.hunk_idx]);
                    }
                    if icon_button(ui, "↑", "Bloco alterado anterior", &p).clicked() {
                        self.ws.diff.hunk_idx = if self.ws.diff.hunk_idx == 0 {
                            hunk_indices.len() - 1
                        } else {
                            self.ws.diff.hunk_idx - 1
                        };
                        self.ws.diff.scroll_to_hunk = Some(hunk_indices[self.ws.diff.hunk_idx]);
                    }
                    ui.label(
                        RichText::new(format!(
                            "{}/{}",
                            self.ws.diff.hunk_idx + 1,
                            hunk_indices.len()
                        ))
                        .font(FontId::monospace(theme::MONO_SMALL))
                        .color(p.text3),
                    );
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                    path_label(ui, &file);
                    if staged {
                        ui.label(
                            RichText::new("preparado")
                                .size(theme::FS_CAPTION)
                                .color(p.success),
                        );
                    }
                    if let Ok(d) = &self.ws.diff.diff
                        && !d.lines.is_empty()
                    {
                        ui.label(
                            RichText::new(format!("+{}", d.added))
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.success),
                        );
                        ui.label(
                            RichText::new(format!("−{}", d.removed))
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.danger),
                        );
                    }
                });
            });
        });
        if copied {
            self.toast_with("Diff copiado.", ToastIcon::Ok, None);
        }
        if open_in_files {
            self.ws.tab = Some(WsTab::Files);
            self.open_preview(ui.ctx(), &full);
            return;
        }
        ui.add_space(theme::SPACE_M);
        let scroll_to = self.ws.diff.scroll_to_hunk.take().or_else(|| {
            if let Ok(d) = &self.ws.diff.diff {
                self.review.take_jump(&file, staged, &d.lines)
            } else {
                None
            }
        });
        let rev_scope = if staged {
            "changes:staged"
        } else {
            "changes:unstaged"
        };
        let rev_sid = self.store.selected_session;
        let hunk_act = match &self.ws.diff.diff {
            Ok(d) if d.lines.is_empty() => {
                ui.horizontal(|ui| {
                    spinner_inline(ui, &p);
                    ui.label(RichText::new("Lendo o diff…").color(p.text3));
                });
                None
            }
            Ok(d) => diff_view(
                ui,
                &p,
                &d.lines,
                path_lang(Path::new(&file)),
                self.ws.code_wrap,
                staged,
                scroll_to,
                rev_sid.map(|sid| (&mut self.review, sid, rev_scope, file.as_str())),
            ),
            Err(note) => {
                empty_note(ui, &p, "⇄", note.lines().next().unwrap_or(""));
                None
            }
        };
        if let Some((line_idx, act)) = hunk_act
            && let Ok(d) = &self.ws.diff.diff
            && let Some(patch) = workspace::build_hunk_patch(&file, &d.lines, line_idx)
        {
            let res = match act {
                HunkAct::Stage => workspace::git_apply_hunk(&ws_dir, &patch, true, false),
                HunkAct::Unstage => workspace::git_apply_hunk(&ws_dir, &patch, true, true),
                HunkAct::Revert => workspace::git_apply_hunk(&ws_dir, &patch, false, true),
            };
            if self.toast_result(res).is_some() {
                self.ws.changes.at = None;
                self.ws.tree.dir_cache.clear();
                self.ws.tree.all_files_stale = true;
                self.ws.preview.reload_at = None;
                self.load_diff(ui.ctx(), proj, file, staged);
            }
        }
    }

    pub(in crate::app) fn terminal_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
        let ws_dir = self.active_workspace_dir(proj);
        // Se o projeto (ou worktree da sessão) mudou de pasta, recria as sessões PTY na pasta nova.
        if self
            .term
            .sessions
            .get(&proj.id)
            .is_some_and(|list| list.iter().any(|s| s.cwd != ws_dir))
        {
            self.term.sessions.remove(&proj.id);
            self.term.active.remove(&proj.id);
        }
        let needs_spawn = self.term.sessions.get(&proj.id).is_none_or(Vec::is_empty);
        if needs_spawn && !self.term.errors.contains_key(&proj.id) {
            match crate::terminal::TerminalSession::spawn(&ws_dir, 24, 80) {
                Ok(session) => {
                    self.term.sessions.entry(proj.id).or_default().push(session);
                    self.term.active.insert(proj.id, 0);
                }
                Err(err) => {
                    self.term.errors.insert(proj.id, err);
                }
            }
        }
        if let Some(err) = self.term.errors.get(&proj.id).cloned() {
            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("Não foi possível abrir o terminal")
                        .font(theme::medium(theme::FS_UI))
                        .color(p.danger),
                );
                ui.add(
                    egui::Label::new(RichText::new(err).size(theme::FS_SMALL).color(p.text2))
                        .wrap(),
                );
                if Btn::new("Tentar de novo", Kind::Secondary)
                    .small()
                    .show(ui, &p)
                    .clicked()
                {
                    self.term.errors.remove(&proj.id);
                }
            });
            return;
        }
        // O nome e se o shell ainda roda; o número só entra havendo mais de um.
        let tab_meta: Vec<(String, bool)> = self
            .term
            .sessions
            .get(&proj.id)
            .map(|list| {
                let many = list.len() > 1;
                list.iter()
                    .enumerate()
                    .map(|(i, t)| {
                        (
                            if many {
                                format!("{} {}", t.shell_name, i + 1)
                            } else {
                                t.shell_name.clone()
                            },
                            !t.is_exited(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active_idx = self
            .term
            .active
            .get(&proj.id)
            .copied()
            .unwrap_or(0)
            .min(tab_meta.len().saturating_sub(1));
        self.term.active.insert(proj.id, active_idx);
        let scripts: Vec<term_extras::ProjectScript> = self
            .term
            .scripts_cache
            .scripts_for_throttled(&ws_dir)
            .to_vec();
        let local_urls: Vec<String> = self
            .term
            .sessions
            .get_mut(&proj.id)
            .and_then(|list| list.get_mut(active_idx))
            .map(|s| s.local_urls().to_vec())
            .unwrap_or_default();
        let mut switch_to: Option<usize> = None;
        let mut close_idx: Option<usize> = None;
        let mut add_tab = false;
        let mut run_script: Option<String> = None;
        let mut head: Option<TermHead> = None;
        let alive = tab_meta.get(active_idx).is_some_and(|(_, alive)| *alive);
        // Um cabeçalho só: as abas (com o estado de cada shell) à esquerda, as ações à direita.
        // (A altura vem dada: um `with_layout` solto tomaria a aba inteira.)
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT_SM),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_XXS;
                let dots = bar_icon(ui, "⋯", "Mais opções", &p);
                egui::Popup::menu(&dots).show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    if alive && menu_item(ui, &p, "🗑", "Limpar a tela", "⌃L").clicked() {
                        head = Some(TermHead::Clear);
                    }
                    if menu_item(ui, &p, "↻", "Reiniciar o shell", "").clicked() {
                        head = Some(TermHead::Restart);
                    }
                });
                if bar_icon(ui, "⧉", "Copiar a seleção ou a tela visível", &p).clicked() {
                    head = Some(TermHead::Copy);
                }
                if bar_icon(
                    ui,
                    "📎",
                    "Anexar a seleção ou as últimas linhas à mensagem",
                    &p,
                )
                .clicked()
                {
                    head = Some(TermHead::Send);
                }
                ui.with_layout(
                    Layout::left_to_right(Align::Center).with_main_wrap(true),
                    |ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(theme::SPACE_XS);
                        for (i, (label, alive)) in tab_meta.iter().enumerate() {
                            let (picked, closed) = term_tab(
                                ui,
                                &p,
                                label,
                                *alive,
                                i == active_idx,
                                tab_meta.len() > 1,
                            );
                            if picked {
                                switch_to = Some(i);
                            }
                            if closed {
                                close_idx = Some(i);
                            }
                        }
                        if bar_icon(ui, "+", "Novo terminal", &p).clicked() {
                            add_tab = true;
                        }
                        if !scripts.is_empty() {
                            let btn = Btn::new("Executar", Kind::Secondary)
                                .small()
                                .chevron()
                                .show(ui, &p);
                            egui::Popup::menu(&btn).show(|ui| {
                                ui.set_width(240.0);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for sc in &scripts {
                                    let resp = menu_item(ui, &p, ">_", &sc.name, sc.source);
                                    if resp.on_hover_text(&sc.run).clicked() {
                                        run_script = Some(sc.run.clone());
                                    }
                                }
                            });
                        }
                        for url in &local_urls {
                            let short = url
                                .strip_prefix("http://")
                                .or_else(|| url.strip_prefix("https://"))
                                .unwrap_or(url);
                            let chip = ui.add(
                                egui::Button::new(
                                    RichText::new(format!("↗ {}", elide_chars(short, 28)))
                                        .font(FontId::monospace(theme::MONO_SMALL))
                                        .color(p.info),
                                )
                                .fill(p.info.gamma_multiply(0.10))
                                .stroke(Stroke::new(1.0, p.info.gamma_multiply(0.35)))
                                .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                            );
                            if chip
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Abrir {url} no navegador"))
                                .clicked()
                            {
                                let _ = open_url(url);
                            }
                        }
                    },
                );
            },
        );
        ui.add_space(theme::SPACE_S);
        if let Some(i) = switch_to {
            self.term.active.insert(proj.id, i);
            self.ws.focus_term = true;
        }
        if let Some(i) = close_idx
            && let Some(tabs) = self.term.sessions.get_mut(&proj.id)
            && tabs.len() > 1
            && i < tabs.len()
        {
            tabs.remove(i);
            let next = if active_idx >= tabs.len() {
                tabs.len() - 1
            } else if i < active_idx {
                active_idx - 1
            } else {
                active_idx
            };
            self.term.active.insert(proj.id, next);
            self.ws.focus_term = true;
        }
        if add_tab
            && let Some(session) =
                self.toast_result(crate::terminal::TerminalSession::spawn(&ws_dir, 24, 80))
        {
            let tabs = self.term.sessions.entry(proj.id).or_default();
            tabs.push(session);
            self.term.active.insert(proj.id, tabs.len() - 1);
            self.ws.focus_term = true;
        }
        let cur_idx = self.term.active.get(&proj.id).copied().unwrap_or(0);
        if let Some(cmd) = run_script
            && let Some(tabs) = self.term.sessions.get_mut(&proj.id)
            && let Some(session) = tabs.get_mut(cur_idx)
        {
            session.queue_text(format!("{cmd}\r"));
            self.ws.focus_term = true;
        }
        let focus = std::mem::take(&mut self.ws.focus_term) || head == Some(TermHead::Clear);
        let action = if let Some(tabs) = self.term.sessions.get_mut(&proj.id)
            && let Some(session) = tabs.get_mut(cur_idx)
        {
            self.term.shown = Some((proj.id, session.id));
            let asked = match head {
                Some(TermHead::Send) => {
                    crate::terminal::TermUiAction::SendToAgent(session.recent_output(40))
                }
                Some(TermHead::Copy) => {
                    ui.ctx().copy_text(session.copy_text());
                    crate::terminal::TermUiAction::Copied
                }
                Some(TermHead::Clear) => {
                    session.clear_screen();
                    crate::terminal::TermUiAction::None
                }
                Some(TermHead::Restart) => crate::terminal::TermUiAction::Restart,
                None => crate::terminal::TermUiAction::None,
            };
            // O que o cabeçalho pediu vale; sem pedido, o que veio do teclado dentro do terminal.
            match (
                asked,
                crate::terminal::show_terminal(ui, session, &p, focus),
            ) {
                (crate::terminal::TermUiAction::None, typed) => typed,
                (asked, _) => asked,
            }
        } else {
            crate::terminal::TermUiAction::None
        };
        match action {
            crate::terminal::TermUiAction::None => {}
            crate::terminal::TermUiAction::Copied => {
                self.toast_with("Copiado.", ToastIcon::Ok, None);
            }
            crate::terminal::TermUiAction::SendToAgent(text) => {
                if text.trim().is_empty() {
                    self.toast("Nada no terminal para enviar.");
                } else {
                    if !self.composer.is_empty() && !self.composer.ends_with('\n') {
                        self.composer.push('\n');
                    }
                    self.composer
                        .push_str(&format!("```\n{}\n```\n", text.trim_end()));
                    self.toast_with(
                        "Saída do terminal adicionada à mensagem.",
                        ToastIcon::Ok,
                        None,
                    );
                }
            }
            crate::terminal::TermUiAction::Restart => {
                if let Some(tabs) = self.term.sessions.get_mut(&proj.id) {
                    match crate::terminal::TerminalSession::spawn(&ws_dir, 24, 80) {
                        Ok(new_sess) if cur_idx < tabs.len() => tabs[cur_idx] = new_sess,
                        Ok(new_sess) => tabs.push(new_sess),
                        Err(e) => {
                            if cur_idx < tabs.len() {
                                tabs.remove(cur_idx);
                            }
                            self.term.errors.insert(proj.id, e);
                        }
                    }
                }
                self.ws.focus_term = true;
                ui.ctx().request_repaint();
            }
        }
    }

    pub(in crate::app) fn context_tab(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(sid) = self.store.selected_session else {
            return;
        };
        let Some(s) = self.store.session_arc(sid) else {
            return;
        };
        let tel = self.run_cwd(&s).and_then(|cwd| {
            crate::slim::context_telemetry_snapshot(&cwd, s.agent_session.as_deref().unwrap_or(""))
        });
        let (used, window) = tel
            .as_ref()
            .filter(|t| t.context_window_tokens > 0)
            .map(|t| (t.estimated_tokens, t.context_window_tokens))
            .unwrap_or(s.context);
        let cache_read = tel.as_ref().map_or(0, |t| t.cache_read_tokens);
        let cache_write = tel.as_ref().map_or(0, |t| t.cache_write_tokens);
        let uncached = tel.as_ref().map_or(0, |t| t.uncached_input_tokens);
        let mut do_compact = false;
        let mut do_undo_rewind = false;
        let mut mem_add: Option<(slim_core::memory::MemoryKind, String)> = None;
        let mut mem_remove: Option<String> = None;
        let busy = self.busy(sid);
        let cwd = self.run_cwd(&s);
        let can_undo_rewind = !busy && cwd.as_deref().is_some_and(crate::slim::has_undo_rewind);
        let mem_entries: Vec<slim_core::memory::MemoryEntry> =
            if let Some(cwd_path) = cwd.as_deref() {
                let fresh = self
                    .ws
                    .memory
                    .cache
                    .as_ref()
                    .is_some_and(|(cached_cwd, at, _)| {
                        cached_cwd == cwd_path && at.elapsed() < Duration::from_secs(2)
                    });
                if !fresh {
                    let loaded = slim_core::memory::load_project_memory(cwd_path);
                    self.ws.memory.cache = Some((cwd_path.to_path_buf(), Instant::now(), loaded));
                }
                self.ws
                    .memory
                    .cache
                    .as_ref()
                    .map(|(_, _, mem)| mem.entries.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

        egui::ScrollArea::vertical().id_salt(("context-tab", sid)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;

            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Janela de contexto").font(theme::medium(theme::FS_SMALL)).color(p.ink));
                    if window > 0 {
                        let pct = ((used as f64 / window as f64) * 100.0).min(100.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0}% · {} / {}", pct, agent::int_br(used), agent::int_br(window))).font(FontId::monospace(theme::MONO_SMALL)).color(p.text2));
                        });
                    }
                });
                if window > 0 {
                    let frac = (used as f32 / window as f32).clamp(0.0, 1.0);
                    let bar_c = context_color(context_pct(used, window), p.accent, &p);
                    let (bar_r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                    ui.painter().rect_filled(bar_r, CornerRadius::same(theme::RADIUS_XS), p.hover);
                    let fill_w = (bar_r.width() * frac).max(if used > 0 { 4.0 } else { 0.0 });
                    ui.painter().rect_filled(egui::Rect::from_min_size(bar_r.min, Vec2::new(fill_w, bar_r.height())), CornerRadius::same(theme::RADIUS_XS), bar_c);
                } else {
                    ui.label(RichText::new("Aguardando a primeira chamada ao provedor nesta sessão.").size(theme::FS_SMALL).color(p.text2));
                }
                if let Some(t) = &tel
                    && (!t.provider.is_empty() || !t.model.is_empty())
                {
                    ui.label(RichText::new(format!("{} · {}", t.provider, t.model)).size(theme::FS_CAPTION).color(p.text3));
                }
            });

            if let Some(t) = &tel {
                let total_b = t.system_bytes + t.tool_schema_bytes + t.history_bytes + t.tool_result_bytes;
                if total_b > 0 {
                    option_group(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.label(RichText::new("Composição do prompt").font(theme::medium(theme::FS_SMALL)).color(p.ink));
                        let segments = [
                            ("Sistema", t.system_bytes, p.accent),
                            ("Ferramentas", t.tool_schema_bytes, p.text2),
                            ("Histórico", t.history_bytes, p.success),
                            ("Saídas de tools", t.tool_result_bytes, p.warning),
                        ];
                        let (bar_r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                        ui.painter().rect_filled(bar_r, CornerRadius::same(theme::RADIUS_XS), p.hover);
                        let mut x = bar_r.left();
                        for (k, (_, bytes, color)) in segments.iter().enumerate() {
                            if *bytes == 0 {
                                continue;
                            }
                            let w = if k + 1 == segments.len() { (bar_r.right() - x).max(0.0) } else { (bar_r.width() * (*bytes as f32 / total_b as f32)).max(2.0) };
                            let seg_r = egui::Rect::from_min_size(egui::pos2(x, bar_r.top()), Vec2::new(w.min(bar_r.right() - x), bar_r.height()));
                            ui.painter().rect_filled(seg_r, CornerRadius::ZERO, *color);
                            x += seg_r.width();
                        }
                        for (label, bytes, color) in segments {
                            let pct = (bytes as f64 / total_b as f64) * 100.0;
                            ui.horizontal(|ui| {
                                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 3.5, color);
                                ui.label(RichText::new(label).size(theme::FS_SMALL).color(p.text2));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{} ({:.0}%)", fmt_size(bytes), pct)).font(FontId::monospace(theme::MONO_SMALL)).color(p.text3));
                                });
                            });
                        }
                    });
                }
            }

            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Prompt cache").font(theme::medium(theme::FS_SMALL)).color(p.ink));
                    if let Some(hit_pct) = tel.as_ref().and_then(crate::slim::ContextTelemetry::cache_hit_pct) {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{hit_pct}% hit")).font(FontId::monospace(theme::MONO_SMALL)).color(if hit_pct >= 60 { p.success } else { p.warning }));
                        });
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "Leitura: {} · Escrita: {} · Sem cache: {}",
                        agent::int_br(cache_read),
                        agent::int_br(cache_write),
                        agent::int_br(uncached)
                    ))
                    .size(theme::FS_CAPTION)
                    .color(p.text3),
                );
                // Os contadores internos ficam atrás de "Detalhes": só são lidos com ele aberto.
                if details_toggle(ui, &p, Id::unique("ctx-detalhes"), "Detalhes") {
                    if let Some(w) = tel.as_ref().map(crate::slim::ContextTelemetry::weighted_tokens).filter(|w| *w > 0) {
                        ui.label(RichText::new(format!("Orçamento ponderado: {} equiv.", agent::int_br(w))).size(theme::FS_CAPTION).color(p.text3));
                    }
                    let idx_stats = slim_core::project_index::aggregate_stats();
                    let (mcp_hits, _) = slim_core::mcp::read_only_cache_stats();
                    let l4_stats = slim_core::cache_db::global_stats();
                    ui.label(
                        RichText::new(format!(
                            "Caches locais · Slab: {} · Trigram: {} · MCP RO: {} · L4: {} · Validações: {}",
                            idx_stats.slab_hits,
                            idx_stats.trigram_docs,
                            mcp_hits,
                            l4_stats.provider_l4_hits,
                            l4_stats.validation_hits,
                        ))
                        .size(theme::FS_CAPTION)
                        .color(p.text3),
                    );
                }
            });

            if let Some(t) = &tel
                && let Some(drift) = &t.drift
            {
                egui::Frame::new()
                    .fill(p.warning.gamma_multiply(0.10))
                    .stroke(Stroke::new(1.0, p.warning.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            let suffix = if t.drift_count > 1 { format!(" · {} ocorrências", t.drift_count) } else { String::new() };
                            ui.label(RichText::new(format!("Drift de cache detectado ({}% hit{suffix})", drift.hit_ratio_pct)).font(theme::medium(theme::FS_SMALL)).color(p.warning));
                            if !drift.cause.is_empty() {
                                let remediation = if drift.cause == "provider_eviction_or_ttl_expired" {
                                    " (keep-alive automático ativado)"
                                } else {
                                    ""
                                };
                                ui.add(egui::Label::new(RichText::new(format!("{}{remediation}", drift.cause)).size(theme::FS_CAPTION).color(p.text2)).wrap());
                            }
                        });
                    });
            }

            if let Some(t) = &tel
                && let Some((before, after, ms)) = t.last_compaction
            {
                ui.label(
                    RichText::new(format!("Última compactação: {} → {} tokens ({ms} ms)", agent::int_br(before), agent::int_br(after)))
                        .size(theme::FS_CAPTION)
                        .color(p.text3),
                );
            }

            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(!busy, |ui| Btn::new("Compactar conversa (/compact)", Kind::Secondary).small().show(ui, &p).clicked())
                    .inner
                {
                    do_compact = true;
                }
                if can_undo_rewind && Btn::new("Desfazer rewind", Kind::Secondary).small().show(ui, &p).clicked() {
                    do_undo_rewind = true;
                }
            });

            if cwd.is_some() {
                option_group(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Memória do projeto").font(theme::medium(theme::FS_SMALL)).color(p.ink));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}/{}", mem_entries.len(), slim_core::memory::MAX_MEMORY_ENTRIES))
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.text3),
                            );
                        });
                    });
                    if mem_entries.is_empty() {
                        ui.label(
                            RichText::new("Nenhuma nota durável salva neste projeto. Use /memory add ou salve abaixo.")
                                .size(theme::FS_CAPTION)
                                .color(p.text3),
                        );
                    } else {
                        for entry in &mem_entries {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(format!("[{}]", entry.kind.label_pt()))
                                        .font(FontId::monospace(theme::MONO_SMALL))
                                        .color(p.text3),
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(&entry.text).size(theme::FS_SMALL).color(p.text2))
                                        .wrap(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_link(ui, "✕", "Remover memória", &p).clicked() {
                                        mem_remove = Some(entry.id.clone());
                                    }
                                });
                            });
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let kind_label = self.ws.memory.kind.label_pt();
                        if Btn::new(kind_label, Kind::Secondary).small().show(ui, &p).clicked() {
                            let all = slim_core::memory::MemoryKind::ALL;
                            let idx = all.iter().position(|k| *k == self.ws.memory.kind).unwrap_or(0);
                            self.ws.memory.kind = all[(idx + 1) % all.len()];
                        }
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.ws.memory.input)
                                .desired_width((ui.available_width() - 78.0).max(90.0))
                                .hint_text("Regra ou comando do projeto..."),
                        );
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let ready = !self.ws.memory.input.trim().is_empty();
                        if ui
                            .add_enabled_ui(ready, |ui| Btn::new("+ Salvar", Kind::Secondary).small().show(ui, &p).clicked())
                            .inner
                            || (enter && ready)
                        {
                            mem_add = Some((self.ws.memory.kind, std::mem::take(&mut self.ws.memory.input)));
                        }
                    });
                });
            }
        });

        if do_compact {
            self.send(sid, "/compact".to_string());
        }
        if do_undo_rewind && let Some(cwd_path) = cwd.as_deref() {
            match crate::slim::undo_last_rewind(cwd_path) {
                Ok(sum) => {
                    self.ws.changes.at = None;
                    self.ws.tree.all_files_stale = true;
                    self.ws.tree.dir_cache.clear();
                    self.ws.preview.stamp = None;
                    self.toast_with(
                        format!(
                            "Rewind desfeito: {} restaurado(s), {} removido(s).",
                            sum.restored_files.len(),
                            sum.removed_files.len()
                        ),
                        ToastIcon::Ok,
                        None,
                    );
                }
                Err(err) => self.toast(err),
            }
        }
        if let Some((kind, text)) = mem_add
            && let Some(cwd_path) = cwd.as_deref()
        {
            match slim_core::memory::add_memory_entry(
                cwd_path,
                kind,
                &text,
                slim_core::memory::MemorySource::User,
            ) {
                Ok(_) => {
                    self.ws.memory.cache = None;
                    self.toast_with("Memória do projeto salva.", ToastIcon::Ok, None);
                }
                Err(err) => self.toast(err),
            }
        }
        if let Some(id) = mem_remove
            && let Some(cwd_path) = cwd.as_deref()
        {
            match slim_core::memory::remove_memory_entry(cwd_path, &id) {
                Ok(_) => self.ws.memory.cache = None,
                Err(err) => self.toast(err),
            }
        }
    }

    // ---------- diálogos ----------
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum HunkAct {
    Stage,
    Unstage,
    Revert,
}

pub(in crate::app) fn file_stamp_of(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

pub(in crate::app) fn diff_changed_lines(old: &[String], new: &[String]) -> HashSet<usize> {
    let mut prefix = 0usize;
    let max_pre = old.len().min(new.len());
    while prefix < max_pre && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < old.len()
        && suffix + prefix < new.len()
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let end = new.len().saturating_sub(suffix);
    (prefix..end).collect()
}

/// As pílulas de ação do cabeçalho de hunk, da direita para a esquerda.
pub(in crate::app) fn hunk_action_labels(staged: bool) -> &'static [&'static str] {
    if staged {
        &["− Tirar"]
    } else {
        &["↩ Reverter", "+ Preparar"]
    }
}

/// O pintor do texto de uma linha do diff. No cabeçalho de hunk ele corta antes das pílulas de ação:
/// sem isso elas são pintadas por cima do texto e os dois ficam ilegíveis.
pub(in crate::app) fn diff_text_painter(
    ui: &Ui,
    r: egui::Rect,
    l: &workspace::DiffLine,
    idx: usize,
    staged: bool,
) -> egui::Painter {
    let painter = ui.painter().clone();
    if l.kind != workspace::DiffKind::Hunk
        || l.raw_hunk.is_none()
        || !hunk_actions_shown(ui, r, idx)
    {
        return painter;
    }
    let font = FontId::proportional(theme::FS_CAPTION);
    let pills: f32 = hunk_action_labels(staged)
        .iter()
        .map(|label| {
            painter
                .layout_no_wrap((*label).to_owned(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
                + HUNK_PILL_PAD
                + HUNK_PILL_GAP
        })
        .sum();
    let mut clip = painter.clip_rect();
    clip.max.x = clip.max.x.min(r.right()) - HUNK_PILL_EDGE - pills - HUNK_PILL_GAP;
    painter.with_clip_rect(clip)
}

pub(in crate::app) fn hunk_action_id(hunk_idx: usize, tag: u8) -> Id {
    Id::unique(("diff-hunk-act", hunk_idx, tag))
}

/// As ações de um hunk só aparecem no cabeçalho em uso: sob o mouse ou com o foco do teclado numa delas.
pub(in crate::app) fn hunk_actions_shown(ui: &Ui, row_rect: egui::Rect, hunk_idx: usize) -> bool {
    ui.rect_contains_pointer(row_rect)
        || ui
            .memory(|m| m.focused())
            .is_some_and(|f| (0..3).any(|tag| f == hunk_action_id(hunk_idx, tag)))
}

/// Folga das pílulas de hunk: até a borda direita, dentro de cada uma (soma dos dois lados) e entre elas.
pub(in crate::app) const HUNK_PILL_EDGE: f32 = 6.0;
pub(in crate::app) const HUNK_PILL_PAD: f32 = 10.0;
pub(in crate::app) const HUNK_PILL_GAP: f32 = 4.0;

pub(in crate::app) fn paint_hunk_actions(
    ui: &mut Ui,
    p: &Palette,
    row_rect: egui::Rect,
    hunk_idx: usize,
    staged: bool,
    has_raw: bool,
) -> Option<(usize, HunkAct)> {
    if !has_raw {
        return None;
    }
    let shown = hunk_actions_shown(ui, row_rect, hunk_idx);
    let font = FontId::proportional(theme::FS_CAPTION);
    let labels = hunk_action_labels(staged);
    let visible_right = ui.clip_rect().right().min(row_rect.right()) - HUNK_PILL_EDGE;
    let btn_h = 16.0;
    let y = row_rect.center().y;
    let click_pill = |right_x: f32, label: &str, color: Color32, tag: u8| -> (f32, bool) {
        let g = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), color);
        let w = g.size().x + HUNK_PILL_PAD;
        let rect = egui::Rect::from_min_size(
            egui::pos2(right_x - w, y - btn_h / 2.0),
            Vec2::new(w, btn_h),
        );
        // Existe sempre, para o teclado chegar nela; só é pintada no cabeçalho em uso.
        let resp = ui.interact(rect, hunk_action_id(hunk_idx, tag), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if shown {
            if resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(theme::RADIUS_S),
                    color.gamma_multiply(0.18),
                );
            }
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(theme::RADIUS_S),
                Stroke::new(1.0, p.border),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(
                egui::pos2(
                    rect.left() + HUNK_PILL_PAD / 2.0,
                    rect.center().y - g.size().y / 2.0,
                ),
                g,
                color,
            );
            focus_ring(ui, &resp, rect, theme::RADIUS_S, p);
        }
        let clicked = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked();
        (rect.left() - HUNK_PILL_GAP, clicked)
    };
    if staged {
        let (_, clicked) = click_pill(visible_right, labels[0], p.text2, 0);
        return clicked.then_some((hunk_idx, HunkAct::Unstage));
    }
    let (next_x, rev_clicked) = click_pill(visible_right, labels[0], p.danger, 1);
    let (_, stg_clicked) = click_pill(next_x, labels[1], p.success, 2);
    if rev_clicked {
        Some((hunk_idx, HunkAct::Revert))
    } else if stg_clicked {
        Some((hunk_idx, HunkAct::Stage))
    } else {
        None
    }
}

/// Diff com calha de números (versão antiga e nova) e "+"/"−" na calha. Só as linhas à vista
/// são desenhadas: um diff grande não pesa.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn diff_view(
    ui: &mut Ui,
    p: &Palette,
    lines: &[workspace::DiffLine],
    lang: &str,
    wrap: bool,
    staged: bool,
    scroll_to_line: Option<usize>,
    mut review: Option<(&mut review::ReviewState, u64, &str, &str)>,
) -> Option<(usize, HunkAct)> {
    use workspace::DiffKind;
    let font = FontId::monospace(theme::MONO);
    let digit = ui
        .painter()
        .layout_no_wrap("0".into(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x;
    let top = lines
        .iter()
        .filter_map(|l| l.old.max(l.new))
        .max()
        .unwrap_or(1);
    // Cabe o "+" de comentar (16), que no hover fica por cima do número.
    let num_w = (digit * top.to_string().len() as f32 + theme::SPACE_M).max(20.0);
    // Coluna estreita: um número só (o novo; o antigo nas linhas apagadas), e o código fica com o resto.
    let cols = if ui.available_width() < 520.0 {
        num_w
    } else {
        num_w * 2.0
    };
    let gutter = cols + DIFF_MARK_W;
    let has_widgets = review
        .as_ref()
        .is_some_and(|(rev, sid, scope, file)| rev.has_inline_widgets(*sid, scope, file));
    let paint_numbers =
        |painter: &egui::Painter, r: egui::Rect, l: &workspace::DiffLine, bg: Color32| {
            if bg.a() > 0 && l.kind != DiffKind::Hunk {
                painter.rect_filled(
                    egui::Rect::from_min_size(r.min, Vec2::new(gutter, r.height())),
                    CornerRadius::ZERO,
                    bg,
                );
            }
            let num = |n: Option<u32>, x: f32| {
                if let Some(n) = n {
                    painter.text(
                        egui::pos2(x, r.top() + CODE_ROW_H / 2.0),
                        egui::Align2::RIGHT_CENTER,
                        n.to_string(),
                        font.clone(),
                        p.text3.gamma_multiply(0.8),
                    );
                }
            };
            if cols > num_w {
                num(l.old, r.left() + num_w - 4.0);
                num(l.new, r.left() + num_w * 2.0 - 4.0);
            } else {
                num(l.new.or(l.old), r.left() + num_w - 4.0);
            }
            let mark = match l.kind {
                DiffKind::Add => "+",
                DiffKind::Del => "−",
                _ => "",
            };
            let mark_c = if l.kind == DiffKind::Add {
                p.success
            } else {
                p.danger
            };
            painter.text(
                egui::pos2(
                    r.left() + cols + DIFF_MARK_W / 2.0,
                    r.top() + CODE_ROW_H / 2.0,
                ),
                egui::Align2::CENTER_CENTER,
                mark,
                font.clone(),
                mark_c,
            );
        };
    let anchored_lines: HashSet<usize> = if has_widgets
        && let Some((rev, sid, scope, file)) = review.as_mut()
    {
        let rctx = review::DiffReviewCtx {
            sid: *sid,
            scope,
            file,
            lines,
        };
        rev.refresh_anchors(&rctx)
    } else {
        HashSet::new()
    };
    let mut act: Option<(usize, HunkAct)> = None;
    if wrap {
        if has_widgets {
            let sa = egui::ScrollArea::vertical()
                .id_salt("diff-wrap")
                .auto_shrink([false, false]);
            let out = sa.show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let width = ui.available_width();
                let text_w = (width - gutter - 16.0).max(60.0);
                let clip = ui.clip_rect().expand(CODE_ROW_H * 4.0);
                let h_id = Id::unique("diff-wrap-widget-heights");
                let mut fh = crate::util::Fnv64::seeded(lines.len() as u64);
                for l in lines {
                    fh.u64(text_sig(&l.text) ^ (l.kind as u64));
                }
                let h_key = (lines.len(), fh.finish_u64(), text_w.to_bits(), digit.to_bits());
                let mut cached_h: Vec<f32> = ui
                    .data(|d| d.get_temp::<((usize, u64, u32, u32), Vec<f32>)>(h_id))
                    .filter(|(k, _)| *k == h_key)
                    .map(|(_, v)| v)
                    .unwrap_or_else(|| vec![0.0; lines.len()]);
                for (i, l) in lines.iter().enumerate() {
                    let has_anchor = anchored_lines.contains(&i);
                    let row_top = ui.cursor().top();
                    let known_h = cached_h.get(i).copied().unwrap_or(0.0);
                    if !has_anchor
                        && scroll_to_line != Some(i)
                        && known_h > 0.0
                        && (row_top > clip.bottom() || row_top + known_h < clip.top())
                    {
                        ui.allocate_exact_size(Vec2::new(width, known_h), Sense::hover());
                        continue;
                    }
                    let (bg, ink) = match l.kind {
                        DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                        DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                        DiffKind::Hunk => (p.hover, p.text3),
                        DiffKind::Same => (Color32::TRANSPARENT, p.text2),
                    };
                    let job = review::diff_line_job(l, lang, p, theme::MONO, ink, text_w);
                    let galley = ui.painter().layout_job(job);
                    let row_h = (galley.size().y + 4.0).max(CODE_ROW_H);
                    if let Some(slot) = cached_h.get_mut(i) {
                        *slot = row_h;
                    }
                    let (r, row_resp) =
                        ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());
                    if scroll_to_line == Some(i) {
                        ui.scroll_to_rect(r, Some(Align::Center));
                    }
                    if bg.a() > 0 {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
                    }
                    if let Some((rev, sid, scope, file)) = review.as_mut() {
                        let rctx = review::DiffReviewCtx {
                            sid: *sid,
                            scope,
                            file,
                            lines,
                        };
                        if rev.is_line_selected(&rctx, i) {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::ZERO,
                                p.info.gamma_multiply(0.14),
                            );
                        }
                    }
                    paint_numbers(ui.painter(), r, l, bg);
                    diff_text_painter(ui, r, l, i, staged).galley(
                        egui::pos2(r.left() + gutter + 8.0, r.top() + 2.0),
                        galley,
                        ink,
                    );
                    if l.kind == DiffKind::Hunk
                        && let Some(a) =
                            paint_hunk_actions(ui, p, r, i, staged, l.raw_hunk.is_some())
                    {
                        act = Some(a);
                    }
                    if let Some((rev, sid, scope, file)) = review.as_mut() {
                        let rctx = review::DiffReviewCtx {
                            sid: *sid,
                            scope,
                            file,
                            lines,
                        };
                        rev.paint_gutter_plus(ui, p, &rctx, i, r, row_resp.hovered());
                        rev.show_after_line(ui, p, &rctx, i, width);
                    }
                }
                ui.data_mut(|d| d.insert_temp(h_id, (h_key, cached_h)));
            });
            scroll_fades(ui, &out, p.sidebar);
            return act;
        }
        let mut h = crate::util::Fnv64::seeded(lines.len() as u64);
        for l in lines {
            h.u64(text_sig(&l.text) ^ (l.kind as u64));
        }
        let sig = h.finish_u64();
        let mut sa = egui::ScrollArea::vertical()
            .id_salt("diff-wrap")
            .auto_shrink([false, false]);
        if let Some(target_idx) = scroll_to_line {
            let text_w = (ui.available_width() - gutter - 16.0).max(60.0);
            let cache_id = ids::diff_wrap_rows(lang);
            let mut cache = ui
                .data(|d| d.get_temp::<WrapRows>(cache_id))
                .unwrap_or_default();
            cache.prepare(lines.len(), sig, text_w, digit, |i| lines[i].text.len());
            if let Some(&y) = cache.offsets.get(target_idx) {
                sa = sa.vertical_scroll_offset(y);
            }
        }
        let out = sa.show_viewport(ui, |ui, vp| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let text_w = (width - gutter - 16.0).max(60.0);
            let cache_id = ids::diff_wrap_rows(lang);
            let mut cache = ui
                .data(|d| d.get_temp::<WrapRows>(cache_id))
                .unwrap_or_default();
            cache.prepare(lines.len(), sig, text_w, digit, |i| lines[i].text.len());
            let range = cache.range(lines.len(), vp);
            if cache.offsets[range.start] > 0.0 {
                ui.allocate_space(Vec2::new(1.0, cache.offsets[range.start]));
            }
            let mut fixes: Vec<(usize, f32)> = Vec::new();
            for i in range.clone() {
                let l = &lines[i];
                let (bg, ink) = match l.kind {
                    DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                    DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                    DiffKind::Hunk => (p.hover, p.text3),
                    DiffKind::Same => (Color32::TRANSPARENT, p.text2),
                };
                let job = review::diff_line_job(l, lang, p, theme::MONO, ink, text_w);
                let galley = ui.painter().layout_job(job);
                let row_h = (galley.size().y + 4.0).max(CODE_ROW_H);
                let (r, row_resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::hover());
                let painter = ui.painter();
                if bg.a() > 0 {
                    painter.rect_filled(r, CornerRadius::ZERO, bg);
                }
                paint_numbers(painter, r, l, bg);
                diff_text_painter(ui, r, l, i, staged).galley(
                    egui::pos2(r.left() + gutter + 8.0, r.top() + 2.0),
                    galley,
                    ink,
                );
                if l.kind == DiffKind::Hunk
                    && let Some(a) = paint_hunk_actions(ui, p, r, i, staged, l.raw_hunk.is_some())
                {
                    act = Some(a);
                }
                if let Some((rev, sid, scope, file)) = review.as_mut() {
                    let rctx = review::DiffReviewCtx {
                        sid: *sid,
                        scope,
                        file,
                        lines,
                    };
                    rev.paint_gutter_plus(ui, p, &rctx, i, r, row_resp.hovered());
                }
                if (row_h - (cache.offsets[i + 1] - cache.offsets[i])).abs() > 0.5 {
                    fixes.push((i, row_h));
                }
            }
            let rem = (cache.offsets[lines.len()] - cache.offsets[range.end]).max(0.0);
            if rem > 0.0 {
                ui.allocate_space(Vec2::new(1.0, rem));
            }
            cache.apply_fixes(&fixes);
            ui.data_mut(|d| d.insert_temp(cache_id, cache));
        });
        scroll_fades(ui, &out, p.sidebar);
        return act;
    }
    let mut sa = egui::ScrollArea::both()
        .id_salt("diff")
        .auto_shrink([false, false]);
    if let Some(target_idx) = scroll_to_line {
        sa = sa.vertical_scroll_offset(target_idx as f32 * CODE_ROW_H);
    }
    if has_widgets {
        let out = sa.show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let clip = ui.clip_rect().expand(CODE_ROW_H * 4.0);
            for (i, l) in lines.iter().enumerate() {
                let has_anchor = anchored_lines.contains(&i);
                let row_top = ui.cursor().top();
                if !has_anchor
                    && scroll_to_line != Some(i)
                    && (row_top > clip.bottom() || row_top + CODE_ROW_H < clip.top())
                {
                    ui.allocate_exact_size(Vec2::new(width, CODE_ROW_H), Sense::hover());
                    continue;
                }
                let (bg, ink) = match l.kind {
                    DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                    DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                    DiffKind::Hunk => (p.hover, p.text3),
                    DiffKind::Same => (Color32::TRANSPARENT, p.text2),
                };
                let job = review::diff_line_job(l, lang, p, theme::MONO, ink, f32::INFINITY);
                let galley = ui.painter().layout_job(job);
                let (r, row_resp) = ui.allocate_exact_size(
                    Vec2::new(width.max(gutter + 8.0 + galley.size().x + 12.0), CODE_ROW_H),
                    Sense::hover(),
                );
                if scroll_to_line == Some(i) {
                    ui.scroll_to_rect(r, Some(Align::Center));
                }
                if bg.a() > 0 {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
                }
                if let Some((rev, sid, scope, file)) = review.as_mut() {
                    let rctx = review::DiffReviewCtx {
                        sid: *sid,
                        scope,
                        file,
                        lines,
                    };
                    if rev.is_line_selected(&rctx, i) {
                        ui.painter().rect_filled(
                            r,
                            CornerRadius::ZERO,
                            p.info.gamma_multiply(0.14),
                        );
                    }
                }
                paint_numbers(ui.painter(), r, l, bg);
                diff_text_painter(ui, r, l, i, staged).galley(
                    egui::pos2(
                        r.left() + gutter + 8.0,
                        r.center().y - galley.size().y / 2.0,
                    ),
                    galley,
                    ink,
                );
                if l.kind == DiffKind::Hunk
                    && let Some(a) = paint_hunk_actions(ui, p, r, i, staged, l.raw_hunk.is_some())
                {
                    act = Some(a);
                }
                if let Some((rev, sid, scope, file)) = review.as_mut() {
                    let rctx = review::DiffReviewCtx {
                        sid: *sid,
                        scope,
                        file,
                        lines,
                    };
                    rev.paint_gutter_plus(ui, p, &rctx, i, r, row_resp.hovered());
                    rev.show_after_line(ui, p, &rctx, i, width);
                }
            }
        });
        scroll_fades(ui, &out, p.sidebar);
        scroll_fades_x(ui, &out, p.sidebar);
        return act;
    }
    let out = sa.show_rows(ui, CODE_ROW_H, lines.len(), |ui, range| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let width = ui.available_width();
        for (off, l) in lines[range.clone()].iter().enumerate() {
            let i = range.start + off;
            let (bg, ink) = match l.kind {
                DiffKind::Add => (p.success.gamma_multiply(0.12), p.ink),
                DiffKind::Del => (p.danger.gamma_multiply(0.12), p.ink),
                DiffKind::Hunk => (p.hover, p.text3),
                DiffKind::Same => (Color32::TRANSPARENT, p.text2),
            };
            let job = review::diff_line_job(l, lang, p, theme::MONO, ink, f32::INFINITY);
            let galley = ui.painter().layout_job(job);
            let (r, row_resp) = ui.allocate_exact_size(
                Vec2::new(width.max(gutter + 8.0 + galley.size().x + 12.0), CODE_ROW_H),
                Sense::hover(),
            );
            let painter = ui.painter();
            if bg.a() > 0 {
                painter.rect_filled(r, CornerRadius::ZERO, bg);
            }
            paint_numbers(painter, r, l, bg);
            diff_text_painter(ui, r, l, i, staged).galley(
                egui::pos2(
                    r.left() + gutter + 8.0,
                    r.center().y - galley.size().y / 2.0,
                ),
                galley,
                ink,
            );
            if l.kind == DiffKind::Hunk
                && let Some(a) = paint_hunk_actions(ui, p, r, i, staged, l.raw_hunk.is_some())
            {
                act = Some(a);
            }
            if let Some((rev, sid, scope, file)) = review.as_mut() {
                let rctx = review::DiffReviewCtx {
                    sid: *sid,
                    scope,
                    file,
                    lines,
                };
                rev.paint_gutter_plus(ui, p, &rctx, i, r, row_resp.hovered());
            }
        }
    });
    scroll_fades(ui, &out, p.sidebar);
    scroll_fades_x(ui, &out, p.sidebar);
    act
}

/// Altura das linhas de código no painel (prévia e diff).
pub(in crate::app) const CODE_ROW_H: f32 = 20.0;
/// A coluna do "+"/"−" na calha do diff.
pub(in crate::app) const DIFF_MARK_W: f32 = 12.0;
/// Largura do conteúdo do painel a partir da qual a lista e o arquivo ficam lado a lado; abaixo
/// disso aparece um de cada vez, e o código ganha a largura toda.
pub(in crate::app) const WS_SPLIT_MIN: f32 = 560.0;

/// Arquivo com números de linha numa calha apagada e realce de sintaxe. Só as linhas à vista são
/// desenhadas; o texto continua selecionável.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn numbered_view(
    ui: &mut Ui,
    p: &Palette,
    id: &str,
    lines: &[String],
    lang: &str,
    wrap: bool,
    changed: Option<(&HashSet<usize>, f32)>,
    sel_range: Option<(usize, usize)>,
) -> Option<(usize, bool)> {
    let font = FontId::monospace(theme::MONO);
    let digit = ui
        .painter()
        .layout_no_wrap("0".into(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x;
    let gutter = digit * lines.len().max(1).to_string().len() as f32 + 16.0;
    let row_tint = |idx: usize| -> Option<Color32> {
        if sel_range.is_some_and(|(lo, hi)| idx >= lo && idx <= hi) {
            Some(p.accent.gamma_multiply(0.16))
        } else if let Some((set, alpha)) = changed
            && alpha > 0.0
            && set.contains(&idx)
        {
            Some(p.warning.gamma_multiply(0.20 * alpha))
        } else {
            None
        }
    };
    let mut clicked: Option<(usize, bool)> = None;
    let shift_held = ui.input(|i| i.modifiers.shift);
    if wrap {
        let mut h = crate::util::Fnv64::seeded(lines.len() as u64);
        for s in lines {
            h.str_fast(s);
        }
        let sig = h.finish_u64();
        let out = egui::ScrollArea::vertical()
            .id_salt((id, "wrap"))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, vp| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                let row_w = ui.available_width();
                let text_w = (row_w - gutter - 18.0).max(60.0);
                let cache_id = Id::unique((id, "wrap-rows"));
                let mut cache = ui
                    .data(|d| d.get_temp::<WrapRows>(cache_id))
                    .unwrap_or_default();
                cache.prepare(lines.len(), sig, text_w, digit, |i| lines[i].len());
                let range = cache.range(lines.len(), vp);
                if cache.offsets[range.start] > 0.0 {
                    ui.allocate_space(Vec2::new(1.0, cache.offsets[range.start]));
                }
                let mut fixes: Vec<(usize, f32)> = Vec::new();
                for i in range.clone() {
                    let line = &lines[i];
                    let tint = row_tint(i);
                    let bg_idx = tint.map(|_| ui.painter().add(egui::Shape::Noop));
                    let row_rect = ui
                        .horizontal_top(|ui| {
                            let (r, g_resp) = ui
                                .allocate_exact_size(Vec2::new(gutter, CODE_ROW_H), Sense::click());
                            let is_sel = sel_range.is_some_and(|(lo, hi)| i >= lo && i <= hi);
                            let num_c = if is_sel {
                                p.accent
                            } else {
                                p.text3.gamma_multiply(0.7)
                            };
                            ui.painter().text(
                                egui::pos2(r.right() - 6.0, r.center().y),
                                egui::Align2::RIGHT_CENTER,
                                (i + 1).to_string(),
                                font.clone(),
                                num_c,
                            );
                            if g_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                clicked = Some((i, shift_held));
                            }
                            let job = if line.is_empty() || lang.is_empty() {
                                let mut fmt = egui::TextFormat::simple(font.clone(), p.ink);
                                fmt.line_height = Some(CODE_ROW_H);
                                let mut j = egui::text::LayoutJob::single_section(
                                    if line.is_empty() {
                                        " ".into()
                                    } else {
                                        line.clone()
                                    },
                                    fmt,
                                );
                                j.wrap.max_width = text_w;
                                j
                            } else {
                                let mut j = code_job_sized(line, lang, p, theme::MONO, p.ink);
                                for sec in &mut j.sections {
                                    sec.format.line_height = Some(CODE_ROW_H);
                                }
                                j.wrap.max_width = text_w;
                                j
                            };
                            ui.add(egui::Label::new(job).wrap());
                        })
                        .response
                        .rect;
                    if let (Some(shape_i), Some(bg_c)) = (bg_idx, tint) {
                        let full_r = egui::Rect::from_min_size(
                            row_rect.min,
                            Vec2::new(
                                row_w.max(row_rect.width()),
                                row_rect.height().max(CODE_ROW_H),
                            ),
                        );
                        ui.painter().set(
                            shape_i,
                            egui::Shape::rect_filled(full_r, CornerRadius::ZERO, bg_c),
                        );
                    }
                    let row_h = row_rect.height().max(CODE_ROW_H);
                    if (row_h - (cache.offsets[i + 1] - cache.offsets[i])).abs() > 0.5 {
                        fixes.push((i, row_h));
                    }
                }
                let rem = (cache.offsets[lines.len()] - cache.offsets[range.end]).max(0.0);
                if rem > 0.0 {
                    ui.allocate_space(Vec2::new(1.0, rem));
                }
                cache.apply_fixes(&fixes);
                ui.data_mut(|d| d.insert_temp(cache_id, cache));
            });
        scroll_fades(ui, &out, p.sidebar);
        return clicked;
    }
    let out = egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, CODE_ROW_H, lines.len(), |ui, range| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
            let avail_w = ui.available_width();
            for (i, line) in lines[range.clone()].iter().enumerate() {
                let line_idx = range.start + i;
                let tint = row_tint(line_idx);
                let bg_idx = tint.map(|_| ui.painter().add(egui::Shape::Noop));
                let row_rect = ui
                    .horizontal(|ui| {
                        ui.set_height(CODE_ROW_H);
                        let (r, g_resp) =
                            ui.allocate_exact_size(Vec2::new(gutter, CODE_ROW_H), Sense::click());
                        let is_sel =
                            sel_range.is_some_and(|(lo, hi)| line_idx >= lo && line_idx <= hi);
                        let num_c = if is_sel {
                            p.accent
                        } else {
                            p.text3.gamma_multiply(0.7)
                        };
                        ui.painter().text(
                            egui::pos2(r.right() - 6.0, r.center().y),
                            egui::Align2::RIGHT_CENTER,
                            (line_idx + 1).to_string(),
                            font.clone(),
                            num_c,
                        );
                        if g_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            clicked = Some((line_idx, shift_held));
                        }
                        if line.is_empty() || lang.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(if line.is_empty() { " " } else { line })
                                        .font(font.clone())
                                        .color(p.ink),
                                )
                                .extend(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(code_job_sized(line, lang, p, theme::MONO, p.ink))
                                    .extend(),
                            );
                        }
                    })
                    .response
                    .rect;
                if let (Some(shape_i), Some(bg_c)) = (bg_idx, tint) {
                    let full_r = egui::Rect::from_min_size(
                        row_rect.min,
                        Vec2::new(avail_w.max(row_rect.width()), CODE_ROW_H),
                    );
                    ui.painter().set(
                        shape_i,
                        egui::Shape::rect_filled(full_r, CornerRadius::ZERO, bg_c),
                    );
                }
            }
        });
    scroll_fades(ui, &out, p.sidebar);
    scroll_fades_x(ui, &out, p.sidebar);
    clicked
}

pub(in crate::app) fn code_job_sized(
    text: &str,
    lang: &str,
    p: &Palette,
    size: f32,
    default_ink: Color32,
) -> egui::text::LayoutJob {
    let fmt = |color| egui::TextFormat {
        font_id: FontId::monospace(size),
        color,
        line_height: Some(size * 1.48),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (r, tok) in code_tokens(lang, text) {
        job.append(&text[at..r.start], 0.0, fmt(default_ink));
        job.append(&text[r.clone()], 0.0, fmt(tok_color(tok, p)));
        at = r.end;
    }
    job.append(&text[at..], 0.0, fmt(default_ink));
    job
}

/// Letra, cor e nome de um estado do git ("M", "A", "D"…), iguais na árvore e na lista de mudanças.
pub(in crate::app) fn change_mark(
    code: &str,
    p: &Palette,
) -> (&'static str, Color32, &'static str) {
    match code {
        "??" | "A" | "AM" => ("A", p.success, "Novo"),
        "D" | "AD" | "MD" => ("D", p.danger, "Apagado"),
        c if c.starts_with('R') => ("R", p.accent, "Renomeado"),
        // Conflito pede ação (vermelho); modificado fica em âmbar, entre o novo e o apagado.
        c if c.contains('U') => ("U", p.danger, "Em conflito"),
        _ => ("M", p.warning, "Modificado"),
    }
}

/// Caminhos absolutos dos arquivos mudados (com o código do git) e todas as pastas acima deles,
/// até a pasta do projeto.
pub(in crate::app) fn changed_paths(
    root: &Path,
    changes: &[Change],
) -> (HashMap<PathBuf, String>, HashSet<PathBuf>) {
    let mut files = HashMap::new();
    let mut dirs = HashSet::new();
    for c in changes {
        let abs = root.join(&c.path);
        for dir in abs.ancestors().skip(1) {
            if dir == root || !dir.starts_with(root) || !dirs.insert(dir.to_path_buf()) {
                break;
            }
        }
        files.insert(abs, c.code.clone());
    }
    (files, dirs)
}

/// Tamanho de arquivo do jeito brasileiro: "820 B", "4,2 KB", "1,3 MB".
pub(in crate::app) fn fmt_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", agent::decimal_br(bytes as f64 / 1024.0, 1)),
        _ => format!("{} MB", agent::decimal_br(bytes as f64 / 1_048_576.0, 1)),
    }
}
