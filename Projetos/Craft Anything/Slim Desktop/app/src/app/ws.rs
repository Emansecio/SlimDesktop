use super::*;

#[derive(Clone, Copy)]
enum FileCtxAct {
    CopyRel,
    CopyFull,
    Mention,
    Reveal,
}

fn file_context_menu(
    row: &egui::Response,
    p: &Palette,
    include_mention: bool,
) -> Option<FileCtxAct> {
    let mut act = None;
    row.context_menu(|ui| {
        ui.set_width(ACTION_MENU_W);
        if menu_item(ui, p, "⧉", "Copiar caminho relativo", "").clicked() {
            act = Some(FileCtxAct::CopyRel);
        }
        if menu_item(ui, p, "⧉", "Copiar caminho completo", "").clicked() {
            act = Some(FileCtxAct::CopyFull);
        }
        if include_mention && menu_item(ui, p, "@", "Mencionar na mensagem", "").clicked() {
            act = Some(FileCtxAct::Mention);
        }
        if menu_item(ui, p, "📂", "Mostrar no Finder", "").clicked() {
            act = Some(FileCtxAct::Reveal);
        }
    });
    act
}

fn push_composer_ref(composer: &mut String, text: &str) {
    if !composer.is_empty() && !composer.ends_with(' ') && !composer.ends_with('\n') {
        composer.push(' ');
    }
    composer.push_str(text);
    composer.push(' ');
}

fn ws_filter_pill(
    ui: &mut Ui,
    p: &Palette,
    (label, font): (&str, FontId),
    min_size: Vec2,
    (text_color, fill, stroke_c): (Color32, Color32, Color32),
    active: Option<bool>,
    tip: &str,
) -> bool {
    let galley = measure_text(ui.painter(), label, font);
    let pad = Vec2::new(8.0, 3.0);
    let want = Vec2::new(
        (galley.size().x + 2.0 * pad.x).max(min_size.x),
        (galley.size().y + 2.0 * pad.y).max(if min_size.y > 0.0 {
            min_size.y
        } else {
            theme::BUTTON_HEIGHT_SM
        }),
    );
    let rad = if want.y <= 25.0 {
        theme::RADIUS_S
    } else {
        theme::ROW_RADIUS
    };
    let (r, resp) = ui.allocate_exact_size(want, Sense::click());
    match active {
        Some(on) => ax_sel(&resp, on, tip),
        None => ax_btn(&resp, tip),
    }
    let h = hover_anim(ui, &resp);
    let bg = if fill.a() > 0 {
        fill.lerp_to_gamma(p.highlight, 0.35 * h)
    } else {
        p.hover.gamma_multiply(h)
    };
    let border = stroke_c.lerp_to_gamma(p.border_strong, 0.45 * h);
    let ink = text_color.lerp_to_gamma(p.ink, 0.35 * h);
    rect_box(
        ui.painter(),
        pressed(ui, &resp, r),
        rad,
        bg,
        Stroke::new(1.0, border),
    );
    galley_mid_y(
        ui.painter(),
        r.center().x - galley.size().x / 2.0,
        r.center().y,
        galley,
        ink,
    );
    focus_ring(ui, &resp, r, rad, p);
    hand(resp).on_hover_text(tip).clicked()
}

fn ws_toggle_pill(
    ui: &mut Ui,
    p: &Palette,
    text: (&str, FontId),
    min_size: Vec2,
    (active, accent): (bool, Color32),
    tip: &str,
) -> bool {
    let fill = if active {
        accent.gamma_multiply(0.16)
    } else if p.dark {
        p.surface
    } else {
        p.raised
    };
    let stroke = if active {
        accent.gamma_multiply(0.55)
    } else {
        p.border
    };
    let ink = if active { accent } else { p.text2 };
    ws_filter_pill(
        ui,
        p,
        text,
        min_size,
        (ink, fill, stroke),
        Some(active),
        tip,
    )
}

fn ws_split_pane(
    app: &mut App,
    ui: &mut Ui,
    p: &Palette,
    has_detail: bool,
    empty: (&str, &str),
    left: impl FnOnce(&mut App, &mut Ui),
    detail: impl FnOnce(&mut App, &mut Ui, bool),
) {
    // Painel estreito: a lista ou o detalhe, um de cada vez com transição direcional suave.
    if ui.available_width() < WS_SPLIT_MIN {
        let view_idx = usize::from(has_detail);
        ws_tab_enter(ui, Id::unique("ws-narrow-view"), view_idx, |ui| {
            if has_detail {
                detail(app, ui, true);
            } else {
                left(app, ui);
            }
        });
        return;
    }
    let h = ui.available_height();
    let total = ui.available_width().max(1.0);
    let left_w = (total * app.ws.split_frac).clamp(180.0, (total - 240.0).max(180.0));
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ui.set_height(h);
            left(app, ui);
        });
        ws_split_handle(ui, p, h, left_w, total, &mut app.ws.split_frac);
        ui.vertical(|ui| {
            ui.set_height(h);
            if has_detail {
                detail(app, ui, false);
            } else {
                empty_note(ui, p, empty.0, empty.1);
            }
        });
    });
}

fn is_png_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

fn load_text_preview(path: &Path) -> Result<Vec<String>, String> {
    workspace::preview_file(path).map(|t| t.lines().map(|l| l.replace('\t', "    ")).collect())
}

fn preview_meta(lines: &Result<Vec<String>, String>, bytes: u64) -> String {
    match lines {
        Ok(l) if l.len() == 1 => format!("1 linha · {}", fmt_size(bytes)),
        Ok(l) => format!(
            "{} linhas · {}",
            agent::int_br(l.len() as u64),
            fmt_size(bytes)
        ),
        Err(_) => fmt_size(bytes),
    }
}

/// Cabeçalho de arquivo com nome em destaque (`medium`) e pasta pai discreta (`text3`).
fn ws_split_path_header(ui: &mut Ui, p: &Palette, path: &str) -> egui::Response {
    let max_w = ui.available_width().max(40.0);
    let name_font = theme::medium(theme::FS_SMALL);
    let dir_font = FontId::proportional(theme::FS_CAPTION);
    let shown = elide_path(path, |t| {
        plain_width(ui.painter(), t, name_font.clone()) <= max_w
    });
    let mut job = egui::text::LayoutJob::default();
    if let Some((dir, name)) = shown.rsplit_once('/') {
        job.append(
            &format!("{dir}/"),
            0.0,
            egui::TextFormat {
                valign: Align::Center,
                ..egui::TextFormat::simple(dir_font, p.text3)
            },
        );
        job.append(
            name,
            0.0,
            egui::TextFormat {
                valign: Align::Center,
                ..egui::TextFormat::simple(name_font, p.ink)
            },
        );
    } else {
        job.append(
            &shown,
            0.0,
            egui::TextFormat {
                valign: Align::Center,
                ..egui::TextFormat::simple(name_font, p.ink)
            },
        );
    }
    ui.add(egui::Label::new(job).truncate()).on_hover_text(path)
}

fn memory_kind_color(kind: slim_core::memory::MemoryKind, p: &Palette) -> Color32 {
    match kind {
        slim_core::memory::MemoryKind::Command => p.info,
        slim_core::memory::MemoryKind::Convention => p.accent,
        slim_core::memory::MemoryKind::Architecture => p.success,
        slim_core::memory::MemoryKind::Gotcha => p.warning,
    }
}

fn paint_git_badge(
    ui: &Ui,
    p: &Palette,
    row: egui::Response,
    code: &str,
    hover_prefix: Option<&str>,
) -> egui::Response {
    let (letter, color, what) = change_mark(code, p);
    let pill = egui::Rect::from_center_size(
        row.rect.right_center() - Vec2::new(14.0, 0.0),
        Vec2::new(18.0, 16.0),
    );
    rect_box(
        ui.painter(),
        pill,
        theme::RADIUS_XS,
        color.gamma_multiply(0.14),
        Stroke::new(1.0, color.gamma_multiply(0.32)),
    );
    paint_text(
        ui.painter(),
        pill.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        FontId::monospace(theme::MONO_SMALL),
        color,
    );
    match hover_prefix {
        Some(rel) => row.on_hover_text(format!("{rel}\n{what}")),
        None => row.on_hover_text(what),
    }
}

impl App {
    fn copy_with_toast(&mut self, ctx: &egui::Context, text: String) {
        ctx.copy_text(text);
        self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
    }

    fn apply_file_ctx_act(&mut self, ctx: &egui::Context, full: &Path, rel: &str, act: FileCtxAct) {
        match act {
            FileCtxAct::CopyRel => self.copy_with_toast(ctx, rel.to_owned()),
            FileCtxAct::CopyFull => self.copy_with_toast(ctx, full.display().to_string()),
            FileCtxAct::Mention => self.composer.push_str(&format!("@{rel} ")),
            FileCtxAct::Reveal => reveal_in_finder(full),
        }
    }

    fn clear_diff_state(&mut self) {
        self.ws.diff.file = None;
        self.ws.diff.diff = Ok(workspace::Diff::default());
    }

    fn invalidate_ws_caches(&mut self, clear_changes_at: bool, clear_diff: bool) {
        self.ws.tree.dir_cache.clear();
        self.ws.tree.all_files_stale = true;
        self.ws.preview.reload_at = None;
        if clear_changes_at {
            self.ws.changes.at = None;
        }
        if clear_diff {
            self.ws.changes.commit_msg.clear();
            self.clear_diff_state();
        }
    }

    fn ws_back_clicked(&self, ui: &mut Ui, p: &Palette, back: bool, tip: &str) -> bool {
        let esc_back = back
            && self.dlg.dialog.is_none()
            && self.tcache.find.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(Key::Escape));
        (back && icon_button(ui, "←", tip, p).clicked()) || esc_back
    }

    fn spawn_png_preview(&mut self, ctx: &egui::Context, path: PathBuf, bytes: u64) {
        self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
        let img_gen = self.ws.preview.image_gen;
        self.ws.preview.image_rx.spawn(ctx, move || {
            let img = png_full(&path);
            (img_gen, path, bytes, img)
        });
    }

    pub(in crate::app) fn available_right_surfaces(&self) -> Vec<RightSurface> {
        let has_session = self
            .store
            .selected_session
            .and_then(|sid| self.store.session(sid))
            .is_some();
        let has_swarm = self
            .store
            .selected_session
            .is_some_and(|sid| self.swarm_of(sid).is_some());
        let sub_n = self
            .store
            .selected_session
            .and_then(|sid| self.with_session_subagents(sid, <[_]>::len))
            .unwrap_or(0);
        let mut list: Vec<RightSurface> = WS_TABS
            .iter()
            .copied()
            .filter(|t| has_session || *t != WsTab::Context)
            .map(RightSurface::Ws)
            .collect();
        if sub_n > 0 || (has_session && self.ws.tab == Some(WsTab::Subagents)) {
            list.push(RightSurface::Ws(WsTab::Subagents));
        }
        if has_session && has_swarm {
            list.push(RightSurface::Swarm);
        }
        list
    }

    pub(in crate::app) fn activate_right_surface(&mut self, surface: RightSurface) {
        match surface {
            RightSurface::Ws(tab) => {
                let pid = self.selected_project_id();
                self.open_ws_tab(pid, tab);
            }
            RightSurface::Swarm => {
                self.swarm.ui.open = true;
                self.store.settings.show_workspace = true;
                self.mark_dirty();
            }
        }
    }

    pub(in crate::app) fn open_surface_picker(&mut self) {
        self.swarm.ui.open = false;
        self.store.settings.show_workspace = true;
        self.ws.tab = None;
        self.mark_dirty();
    }

    fn surface_badge_count(&self, surface: RightSurface) -> usize {
        match surface {
            RightSurface::Ws(WsTab::Changes) => {
                self.ws.changes.changes.as_ref().map_or(0, |c| c.len())
            }
            RightSurface::Ws(WsTab::Subagents) => self
                .store
                .selected_session
                .and_then(|sid| self.with_session_subagents(sid, <[_]>::len))
                .unwrap_or(0),
            _ => 0,
        }
    }

    /// Controle unificado no topo da barra lateral direita: botão `＋` (volta ao seletor
    /// "Abrir painel") + seletor compacto da superfície ativa.
    pub(in crate::app) fn surface_switcher_controls(&mut self, ui: &mut Ui, active: RightSurface) {
        let p = self.theme.palette;
        if icon_button(ui, "＋", "Abrir painel", &p).clicked() {
            self.open_surface_picker();
            return;
        }
        let surfaces = self.available_right_surfaces();
        let count = self.surface_badge_count(active);
        let title = if count > 0 {
            format!("{}  {count}", active.label())
        } else {
            active.label().to_string()
        };
        let font = theme::medium(theme::FS_UI);
        let galley = measure_text(ui.painter(), &title, font);
        let pill_w = (10.0 + 16.0 + 6.0 + galley.size().x + 6.0 + 12.0 + 8.0)
            .min(ui.available_width().max(84.0));
        let (r, resp) = ui.allocate_exact_size(Vec2::new(pill_w, WS_TABS_H), Sense::click());
        ax_btn(&resp, &format!("Painel: {}", active.label()));
        let popup_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        let h = composer::paint_hover_row(ui, &resp, r, theme::ROW_RADIUS, &p, popup_open, false);
        let fg = p.ink;
        paint_icon(
            ui.painter(),
            egui::pos2(r.left() + 16.0, r.center().y),
            active.icon(),
            14.0,
            p.text2.lerp_to_gamma(fg, h.max(0.35)),
        );
        let text_max = (r.width() - 50.0).max(20.0);
        paint_elided(
            ui.painter(),
            egui::pos2(r.left() + 30.0, r.center().y),
            &title,
            theme::medium(theme::FS_UI),
            fg,
            text_max,
        );
        paint_flip_chevron(
            ui.painter(),
            egui::pos2(r.right() - 12.0, r.center().y),
            if popup_open { 1.0 } else { 0.0 },
            p.text3.lerp_to_gamma(p.ink, h),
        );
        focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);

        let mut picked: Option<RightSurface> = None;
        let mut go_picker = false;
        action_popup(&resp.on_hover_text("Trocar painel"), |ui| {
            ui.set_width(ACTION_MENU_W);
            for s in &surfaces {
                let n = self.surface_badge_count(*s);
                let label = if n > 0 {
                    format!("{} ({n})", s.label())
                } else {
                    s.label().to_string()
                };
                let keys = fmt_keys(s.shortcut());
                let row = MenuRow {
                    lead: Some((s.icon(), if *s == active { p.ink } else { p.text2 })),
                    title: &label,
                    trailing: &keys,
                    selected: *s == active,
                    ..MenuRow::default()
                }
                .show(ui, &p);
                if row.clicked() {
                    picked = Some(*s);
                }
            }
            providers::hairline(ui, &p);
            if menu_item(ui, &p, "＋", "Abrir painel", "").clicked() {
                go_picker = true;
            }
        });
        if go_picker {
            self.open_surface_picker();
        } else if let Some(next) = picked {
            self.activate_right_surface(next);
        }
    }

    fn surface_picker_view(&mut self, ui: &mut Ui, surfaces: &[RightSurface]) {
        let p = self.theme.palette;

        // Atalhos de tecla única (T, F, D, C, A, S) enquanto o seletor estiver aberto sem campo focado.
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && self.dlg.dialog.is_none() {
            let picked_key = ui.ctx().input_mut(|i| {
                if i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt {
                    return None;
                }
                const KEYS: [(Key, &str); 6] = [
                    (Key::T, "T"),
                    (Key::F, "F"),
                    (Key::D, "D"),
                    (Key::C, "C"),
                    (Key::A, "A"),
                    (Key::S, "S"),
                ];
                for (k, tag) in KEYS {
                    if let Some(&s) = surfaces.iter().find(|s| s.surface_key() == tag)
                        && i.consume_key(egui::Modifiers::NONE, k)
                    {
                        return Some(s);
                    }
                }
                None
            });
            if let Some(surface) = picked_key {
                self.activate_right_surface(surface);
                return;
            }
        }

        egui::Frame::new()
            .inner_margin(Margin {
                left: 14,
                right: 14,
                top: 10,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (plus_r, _) =
                        ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::hover());
                    paint_icon(ui.painter(), plus_r.center(), "＋", 15.0, p.text3);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", "Fechar painel (⌘⌥B)", &p).clicked() {
                            self.store.settings.show_workspace = false;
                            self.swarm.ui.open = false;
                            self.mark_dirty();
                        }
                    });
                });

                let row_h = 36.0;
                let row_gap = 4.0;
                let block_h = 24.0 + 16.0 + surfaces.len() as f32 * (row_h + row_gap) - row_gap;
                let avail_h = ui.available_height();
                let top_pad = ((avail_h - block_h) * 0.42).clamp(18.0, 260.0);
                ui.add_space(top_pad);

                let list_w = (ui.available_width() - 32.0).clamp(176.0, 264.0);
                let side_pad = ((ui.available_width() - list_w) * 0.5).max(0.0);

                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Abrir painel")
                            .font(theme::medium(theme::FS_UI))
                            .color(p.ink),
                    );
                });
                ui.add_space(16.0);

                let mut picked: Option<RightSurface> = None;
                for &surface in surfaces {
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(list_w, row_h), Sense::click());
                        ax_btn(
                            &resp,
                            &format!("{} ({})", surface.label(), surface.surface_key()),
                        );
                        let h = composer::paint_hover_row(
                            ui,
                            &resp,
                            r,
                            theme::RADIUS_M,
                            &p,
                            false,
                            false,
                        );
                        let icon_col = p.text2.lerp_to_gamma(p.ink, h);
                        let text_col = p.text2.lerp_to_gamma(p.ink, h.max(0.45));
                        paint_icon(
                            ui.painter(),
                            egui::pos2(r.left() + 18.0, r.center().y),
                            surface.icon(),
                            15.0,
                            icon_col,
                        );
                        let label_g = measure_text(
                            ui.painter(),
                            surface.label(),
                            theme::medium(theme::FS_UI),
                        );
                        let label_x = r.left() + 38.0;
                        galley_mid_y(
                            ui.painter(),
                            label_x,
                            r.center().y,
                            label_g.clone(),
                            text_col,
                        );

                        let count = self.surface_badge_count(surface);
                        if count > 0 {
                            let badge = count.to_string();
                            let bg = p.ink.gamma_multiply(if p.dark { 0.10 } else { 0.07 });
                            paint_tag(
                                ui.painter(),
                                egui::pos2(label_x + label_g.size().x + 8.0, r.center().y),
                                &badge,
                                p.text2,
                                bg,
                            );
                        }

                        // Tecla de atalho estilizada em keycap à direita (T, F, D, C, A, S).
                        let key_rect = egui::Rect::from_center_size(
                            egui::pos2(r.right() - 18.0, r.center().y),
                            Vec2::splat(22.0),
                        );
                        let key_fill = p.raised.lerp_to_gamma(p.highlight, h);
                        let key_stroke = p.border.lerp_to_gamma(p.border_strong, h);
                        ui.painter().rect(
                            key_rect,
                            CornerRadius::same(theme::RADIUS_S),
                            key_fill,
                            Stroke::new(1.0, key_stroke),
                            egui::StrokeKind::Inside,
                        );
                        paint_text(
                            ui.painter(),
                            key_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            surface.surface_key(),
                            FontId::monospace(theme::FS_CAPTION),
                            p.text3.lerp_to_gamma(p.ink, h),
                        );
                        focus_ring(ui, &resp, r, theme::RADIUS_M, &p);
                        if hand(resp)
                            .on_hover_text(if surface.shortcut().is_empty() {
                                format!("Abrir {}", surface.label())
                            } else {
                                format!("Abrir {} ({})", surface.label(), surface.shortcut())
                            })
                            .clicked()
                        {
                            picked = Some(surface);
                        }
                    });
                    ui.add_space(row_gap);
                }

                if let Some(surface) = picked {
                    self.activate_right_surface(surface);
                }
            });
    }

    pub(in crate::app) fn workspace_panel(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.drawn.workspace = true;
        let Some(proj) = self
            .selected_project_id()
            .and_then(|id| self.store.project(id))
            .cloned()
        else {
            return;
        };
        self.switch_ws_project(proj.id);
        let ws_dir = self.active_workspace_dir(&proj);
        self.sync_ws_dir(ui.ctx(), &ws_dir);
        // Invalidação dirigida por FSEvents: se `fs_epoch` avançou no daemon, limpa o cache da árvore.
        if let Some(daemon) = &self.ws.index.daemon {
            let fs_epoch = daemon.fs_epoch();
            if fs_epoch != self.ws.index.fs_epoch {
                self.ws.index.fs_epoch = fs_epoch;
                self.invalidate_ws_caches(false, false);
            }
        }
        if self.fs_kind(&ws_dir) == FsKind::Dir {
            self.poll_changes(ui.ctx(), &proj);
        }
        let surfaces = self.available_right_surfaces();
        let active_tab = self
            .ws
            .tab
            .filter(|t| surfaces.contains(&RightSurface::Ws(*t)));
        let Some(tab) = active_tab else {
            self.surface_picker_view(ui, &surfaces);
            return;
        };
        let tab_idx = surfaces
            .iter()
            .position(|s| *s == RightSurface::Ws(tab))
            .unwrap_or(0);
        // Topo a 10 px: o seletor (28 px) fica na mesma altura do título da conversa ao lado.
        egui::Frame::new()
            .inner_margin(Margin {
                left: 14,
                right: 14,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.surface_switcher_controls(ui, RightSurface::Ws(tab));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if icon_button(ui, "✕", "Fechar painel (⌘⌥B)", &p).clicked() {
                            self.store.settings.show_workspace = false;
                            self.swarm.ui.open = false;
                            self.mark_dirty();
                        }
                        let spin_t = anim_progress(ui.ctx(), self.ws.refresh_since, 0.32);
                        let refreshing = spin_t < 1.0 || self.ws.changes.rx.is_busy();
                        let refresh_resp =
                            icon_button(ui, "↻", "Atualizar arquivos e diffs", &p);
                        if refreshing && ui.is_rect_visible(refresh_resp.rect) {
                            let dot = egui::pos2(
                                refresh_resp.rect.right() - 5.0,
                                refresh_resp.rect.top() + 5.0,
                            );
                            ui.painter().circle_filled(
                                dot,
                                2.2,
                                p.accent.gamma_multiply(1.0 - 0.5 * spin_t),
                            );
                        }
                        if refresh_resp.clicked() {
                            self.ws.refresh_since = ui.input(|i| i.time);
                            self.ws.changes.branch = workspace::git_branch(&ws_dir);
                            self.invalidate_ws_caches(true, false);
                        }
                    });
                });
                ui.add_space(6.0);
                // Faixa discreta de contexto do workspace: pasta clicável + branch git + hairline.
                let full_path = agent::short_path(&ws_dir);
                let branch = self.ws.changes.branch.clone();
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 20.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if let Some(br) = &branch {
                            let short_br = elide_chars(br, 24);
                            ws_status_pill(ui, &format!("⎇ {short_br}"), p.text2, true)
                                .on_hover_text(format!("Branch atual: {br}"));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (ir, _) =
                                ui.allocate_exact_size(Vec2::new(12.0, 16.0), Sense::hover());
                            paint_icon(ui.painter(), ir.center(), "📁", 11.5, p.text3);
                            let avail = ui.available_width().max(32.0);
                            let font = FontId::proportional(theme::FS_CAPTION);
                            let shown = elide_path(&full_path, |t| {
                                plain_width(ui.painter(), t, font.clone()) <= avail
                            });
                            let r = ui.add(
                                egui::Label::new(
                                    RichText::new(&shown).font(font).color(p.text3),
                                )
                                .truncate()
                                .sense(Sense::click()),
                            );
                            if hand(r)
                                .on_hover_text(format!(
                                    "{full_path}\nClique para copiar o caminho"
                                ))
                                .clicked()
                            {
                                self.copy_with_toast(ui.ctx(), ws_dir.display().to_string());
                            }
                        });
                    },
                );
                ui.add_space(6.0);
                let (line_r, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter()
                    .hline(line_r.x_range(), line_r.center().y, Stroke::new(1.0, p.border));
                ui.add_space(theme::SPACE_M);
                if self.fs_kind(&ws_dir) != FsKind::Dir {
                    ui.label(
                        RichText::new(
                            "A pasta deste projeto não foi encontrada. Edite o projeto e escolha a pasta de novo.",
                        )
                        .color(p.danger),
                    );
                    return;
                }
                ws_tab_enter(ui, Id::unique("ws-tabs"), tab_idx, |ui| match tab {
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
                self.ws.tree.all_files_index = Some(workspace::FileIndex::new(files.clone()));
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
        let focus_filter = std::mem::take(&mut self.ws.tree.focus_filter);
        let tree = |this: &mut Self, ui: &mut Ui| {
            ui.horizontal(|ui| {
                let collapse = !this.ws.tree.open_dirs.is_empty() && this.ws.tree.filter.is_empty();
                let avail = ui.available_width();
                let mod_lbl = if avail >= 235.0 {
                    "Modificados"
                } else if avail >= 165.0 {
                    "Mod."
                } else {
                    "M"
                };
                let mod_w = if mod_lbl == "M" {
                    26.0
                } else {
                    (plain_width(ui.painter(), mod_lbl, FontId::proportional(theme::FS_SMALL))
                        + 14.0)
                        .ceil()
                };
                let reserve = mod_w
                    + 6.0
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
                if ws_toggle_pill(
                    ui,
                    &p,
                    (mod_lbl, FontId::proportional(theme::FS_SMALL)),
                    Vec2::new(mod_w, theme::BUTTON_HEIGHT_SM),
                    (mod_on, p.warning),
                    "Mostrar apenas arquivos modificados no git",
                ) {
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
            if !q.is_empty() || this.ws.tree.modified_only {
                let mut clear_filters = false;
                ui.horizontal(|ui| {
                    let summary = if q.is_empty() {
                        format!(
                            "{} no git",
                            plural(
                                this.ws.changes.changed.len(),
                                "arquivo modificado",
                                "arquivos modificados"
                            )
                        )
                    } else {
                        "Filtrando arquivos".to_string()
                    };
                    ui.label(
                        RichText::new(summary)
                            .size(theme::FS_CAPTION)
                            .color(p.text3),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let clear_r = ui.add(
                            egui::Label::new(
                                RichText::new("Limpar")
                                    .size(theme::FS_CAPTION)
                                    .color(p.text2),
                            )
                            .sense(Sense::click()),
                        );
                        if hand(clear_r).clicked() {
                            clear_filters = true;
                        }
                    });
                });
                if clear_filters {
                    this.ws.tree.filter.clear();
                    this.ws.tree.modified_only = false;
                }
                ui.add_space(theme::SPACE_XS);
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
                    let hits: std::rc::Rc<[String]> = match &this.ws.tree.hits {
                        Some((hq, h)) if *hq == q => h.clone(),
                        _ => {
                            let h: std::rc::Rc<[String]> = match &this.ws.tree.all_files_index {
                                Some(idx) if idx.files() == files.as_slice() => {
                                    idx.match_files(&q, 120).into()
                                }
                                _ => {
                                    let idx = workspace::FileIndex::new(files.clone());
                                    let matched: std::rc::Rc<[String]> =
                                        idx.match_files(&q, 120).into();
                                    this.ws.tree.all_files_index = Some(idx);
                                    matched
                                }
                            };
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
                    let mut ctx_act: Option<(PathBuf, String, FileCtxAct)> = None;
                    for rel in visible_hits {
                        let full = ws_dir.join(rel);
                        let selected = this.ws.preview.file.as_ref() == Some(&full);
                        let change = this.ws.changes.changed.get(&full).cloned();
                        let trail = if change.is_some() { 22.0 } else { 0.0 };
                        let tint = change.as_deref().map(|c| change_mark(c, &p).1);
                        let row = list_row_with(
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
                        let row = if let Some(code) = &change {
                            paint_git_badge(ui, &p, row, code, Some(rel))
                        } else {
                            row.on_hover_text(rel)
                        };
                        if row.clicked() {
                            this.open_preview(ui.ctx(), &full);
                        }
                        if let Some(a) = file_context_menu(&row, &p, true) {
                            ctx_act = Some((full, rel.clone(), a));
                        }
                    }
                    if let Some((full, rel, act)) = ctx_act {
                        this.apply_file_ctx_act(ui.ctx(), &full, &rel, act);
                    }
                });
            scroll_fades(ui, &out, p.sidebar);
        };
        ws_split_pane(
            self,
            ui,
            &p,
            self.ws.preview.file.is_some(),
            ("📄", "Escolha um arquivo para ver o conteúdo."),
            tree,
            |this, ui, back| this.file_view(ui, proj, back),
        );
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
                self.ws.preview.lines = Err(
                    "Não foi possível exibir esta imagem (formato inválido ou acima do limite)."
                        .into(),
                );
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
        self.ws.preview.stamp = new_stamp;
        if is_png_path(&path) {
            self.spawn_png_preview(ctx, path, bytes);
            return;
        }
        let next = load_text_preview(&path);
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
                    self.ws.preview.sel_anchor =
                        self.ws.preview.sel_anchor.map(|a| a.min(new.len() - 1));
                }
            } else if new.is_empty() {
                self.ws.preview.sel_anchor = None;
            } else if let Some(a) = self.ws.preview.sel_anchor
                && a >= new.len()
            {
                self.ws.preview.sel_anchor = Some(new.len() - 1);
            }
        }
        self.ws.preview.meta = preview_meta(&next, bytes);
        self.ws.preview.lines = next;
    }

    /// O arquivo aberto no painel: nome, tamanho, ações e o conteúdo com números de linha (ou imagem PNG).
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
        let mut went_back = false;
        ui.horizontal(|ui| {
            if self.ws_back_clicked(ui, &p, back, "Voltar aos arquivos (Esc)") {
                self.ws.preview.file = None;
                self.ws.preview.image = None;
                self.ws.preview.image_rx.clear();
                self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
                went_back = true;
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
                    ws_split_path_header(ui, &p, &rel);
                    if !self.ws.preview.meta.is_empty() {
                        ws_status_pill(ui, &self.ws.preview.meta, p.text3, true);
                    }
                });
            });
        });
        if went_back {
            return;
        }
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
            let (mut copy_sel, mut clear_sel) = (false, false);
            card(
                ui,
                p.raised,
                p.accent.gamma_multiply(0.35),
                theme::RADIUS_S,
                Margin {
                    left: 8,
                    right: 6,
                    top: 4,
                    bottom: 4,
                },
                |ui| {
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
                            let ghost_btn = |ui: &mut Ui, txt: RichText, fill: Color32, rad: u8| {
                                hand(
                                    ui.add(
                                        egui::Button::new(txt)
                                            .fill(fill)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(rad)),
                                    ),
                                )
                            };
                            if ghost_btn(
                                ui,
                                RichText::new("⧉ Copiar")
                                    .size(theme::FS_CAPTION)
                                    .color(p.text2),
                                Color32::TRANSPARENT,
                                0,
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(lines[lo..=hi].join("\n"));
                                copy_sel = true;
                            }
                            if ghost_btn(
                                ui,
                                RichText::new("? Explicar")
                                    .size(theme::FS_CAPTION)
                                    .color(p.text2),
                                Color32::TRANSPARENT,
                                0,
                            )
                            .clicked()
                            {
                                push_composer_ref(
                                    &mut self.composer,
                                    &format!("Explique {mention}"),
                                );
                            }
                            if ghost_btn(
                                ui,
                                RichText::new(mention.as_str())
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.ink),
                                p.hover,
                                theme::RADIUS_S,
                            )
                            .on_hover_text("Inserir referência cirúrgica na mensagem")
                            .clicked()
                            {
                                push_composer_ref(&mut self.composer, &mention);
                            }
                        });
                    });
                },
            );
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
            card(
                ui,
                p.code_bg,
                p.border,
                theme::ROW_RADIUS,
                Margin::same(10),
                |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.add(
                            egui::Image::new((tex.id(), size))
                                .corner_radius(CornerRadius::same(theme::RADIUS_S)),
                        );
                    });
                },
            );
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
            Ok(lines) => {
                let mut clicked = None;
                egui::Frame::new()
                    .fill(p.code_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_M))
                    .inner_margin(Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        clicked = numbered_view(
                            ui,
                            &p,
                            "preview",
                            lines,
                            lang,
                            self.ws.code_wrap,
                            changed_info,
                            sel_range,
                        );
                    });
                clicked
            }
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
            let (entries, more) = self
                .ws
                .index
                .daemon
                .as_ref()
                .and_then(|d| d.list_dir(dir).ok())
                .map(|children| {
                    let total = children.len();
                    let cap = workspace::MAX_ENTRIES_PER_DIR;
                    let list: Vec<Entry> = children
                        .iter()
                        .take(cap)
                        .map(|c| Entry {
                            name: c.name.clone(),
                            path: dir.join(&c.name),
                            is_dir: c.is_dir,
                        })
                        .collect();
                    (list, total.saturating_sub(cap))
                })
                .unwrap_or_else(|| workspace::list_dir_counted(dir).unwrap_or_default());
            self.ws
                .tree
                .dir_cache
                .insert(dir.clone(), (entries.into(), more));
        }
        let Some((entries, more)) = self.ws.tree.dir_cache.get(dir).cloned() else {
            return;
        };
        let mut ctx_act: Option<(PathBuf, FileCtxAct)> = None;
        for e in entries.iter() {
            let has_mark = if e.is_dir {
                self.ws.changes.changed_dirs.contains(&e.path)
            } else {
                self.ws.changes.changed.contains_key(&e.path)
            };
            if self.ws.tree.modified_only && !has_mark {
                continue;
            }
            let open = e.is_dir && self.ws.tree.open_dirs.contains(&e.path);
            let selected = self.ws.preview.file.as_ref() == Some(&e.path);
            if !open
                && !ui.is_rect_visible(egui::Rect::from_min_size(
                    ui.cursor().min,
                    Vec2::new(ui.available_width(), WS_ROW_H),
                ))
            {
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
            let trail = if has_mark { 22.0 } else { 0.0 };
            let tint = (!e.is_dir)
                .then(|| {
                    self.ws
                        .changes
                        .changed
                        .get(&e.path)
                        .map(|c| change_mark(c, &p).1)
                })
                .flatten();
            let lead = if e.is_dir {
                Lead::Folder { open }
            } else {
                ws_file_lead(&e.name, &p)
            };
            let mut row = list_row_with(
                ui, &p, indent, lead, &e.name, None, false, trail, selected, tint,
            );
            if e.is_dir {
                if has_mark {
                    let dot_c = row.rect.right_center() - Vec2::new(14.0, 0.0);
                    ui.painter()
                        .circle_filled(dot_c, 4.5, p.warning.gamma_multiply(0.20));
                    ui.painter().circle_filled(dot_c, 2.8, p.warning);
                    row = row.on_hover_text("Contém alterações no git");
                }
            } else if let Some(code) = self.ws.changes.changed.get(&e.path) {
                row = paint_git_badge(ui, &p, row, code, None);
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
            if let Some(a) = file_context_menu(&row, &p, !e.is_dir) {
                ctx_act = Some((e.path.clone(), a));
            }
            if e.is_dir && open {
                let x = row.rect.left() + theme::SPACE_M + indent + 5.0;
                let from = row.rect.bottom() + 1.0;
                self.tree(ui, &e.path, depth + 1);
                let to = ui.cursor().top() - ui.spacing().item_spacing.y - 4.0;
                if to > from {
                    let guide_c = if row.hovered() {
                        p.border_strong
                    } else {
                        p.border
                    };
                    ui.painter().vline(x, from..=to, Stroke::new(1.0, guide_c));
                }
            }
        }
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
        if let Some((path, act)) = ctx_act {
            let (ws_dir, proj_path) = self
                .selected_project_id()
                .and_then(|id| self.store.project(id))
                .map(|pr| (self.active_workspace_dir(pr), pr.path.clone()))
                .unwrap_or_default();
            let rel = rel_to_workspace(&path, &ws_dir, &proj_path);
            self.apply_file_ctx_act(ui.ctx(), &path, &rel, act);
        }
    }

    /// Pergunta ao git o que mudou, fora da tela, e atualiza as marcas da árvore e o diff aberto.
    pub(in crate::app) fn poll_changes(&mut self, ctx: &egui::Context, proj: &Project) {
        let ws_dir = self.active_workspace_dir(proj);
        self.sync_ws_dir(ctx, &ws_dir);
        if let Some((dir, res)) = self.ws.changes.commit_rx.poll() {
            match res {
                Ok(summary) => {
                    if dir == ws_dir {
                        self.invalidate_ws_caches(true, true);
                    }
                    self.toast_with(summary, ToastIcon::Ok, None);
                }
                Err(e) => self.toast_error(e),
            }
        }
        if let Some(got) = self.ws.changes.rx.poll_raw() {
            self.ws.changes.loaded = true;
            self.ws.changes.at = Some(Instant::now());
            self.ws.changes.branch = workspace::git_branch(&ws_dir);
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

    /// Sincroniza `self.ws.dir` com `ws_dir` (limpando caches do diretório anterior e iniciando o índice).
    pub(in crate::app) fn sync_ws_dir(&mut self, ctx: &egui::Context, ws_dir: &Path) {
        if self.ws.dir.as_deref() == Some(ws_dir) {
            return;
        }
        let switching = self.ws.dir.is_some();
        self.ws.dir = Some(ws_dir.to_path_buf());
        self.ws.tree.dir_cache.clear();
        self.ws.tree.all_files = None;
        self.ws.tree.all_files_index = None;
        self.ws.tree.all_files_rx.clear();
        self.ws.tree.all_files_stale = false;
        self.ws.tree.hits = None;
        self.ws.changes.changes = None;
        self.ws.changes.changed.clear();
        self.ws.changes.changed_dirs.clear();
        self.ws.changes.at = None;
        self.ws.changes.loaded = false;
        self.ws.changes.rx.clear();
        self.clear_diff_state();
        self.ws.diff.rx.clear();
        if switching {
            self.ws.preview.file = None;
            self.ws.preview.reload_at = None;
        }
        self.ws.changes.discard_confirm = None;
        self.ws.changes.branch = workspace::git_branch(ws_dir);
        self.ws.index.wake = None;
        #[cfg(not(test))]
        {
            self.ws.index.daemon = slim_core::project_index::for_workspace(ws_dir).ok();
        }
        // Em testes, `for_workspace` deixaria um watcher FSEvents e uma thread de índice por
        // diretório temporário vivo até o fim do processo; os testes que precisam do índice o
        // instalam explicitamente.
        #[cfg(test)]
        {
            self.ws.index.daemon = None;
        }
        self.ws.index.fs_epoch = self.ws.index.daemon.as_ref().map_or(0, |d| d.fs_epoch());
        self.ws.index.git_epoch = 0;
        if let Some(daemon) = &self.ws.index.daemon {
            let repaint_ctx = ctx.clone();
            self.ws.index.wake = Some(daemon.register_wake_hook(std::sync::Arc::new(move || {
                repaint_ctx.request_repaint();
            })));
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
            let res = workspace::git_diff_mode_parsed(&dir, &file, staged);
            (file, staged, res)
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
        if is_png_path(path) {
            self.ws.preview.lines = Ok(Vec::new());
            self.ws.preview.meta = format!("Carregando imagem ({})…", fmt_size(bytes));
            self.ws.preview.file = Some(path.to_path_buf());
            self.spawn_png_preview(ctx, path.to_path_buf(), bytes);
            return;
        }
        self.ws.preview.image_gen = self.ws.preview.image_gen.wrapping_add(1);
        let lines = load_text_preview(path);
        self.ws.preview.meta = preview_meta(&lines, bytes);
        self.ws.preview.lines = lines;
        self.ws.preview.file = Some(path.to_path_buf());
    }

    pub(in crate::app) fn session_touched_rel_paths(
        &mut self,
        sid: u64,
        proj: &Project,
    ) -> std::rc::Rc<HashSet<String>> {
        let Some(sess) = self.store.session_arc(sid) else {
            return std::rc::Rc::default();
        };
        let ws_dir = self.active_workspace_dir(proj);
        if let Some((csid, crev, cws, cproj, cached)) = &self.ws.changes.session_touched_cache
            && *csid == sid
            && *crev == sess.rev
            && *cws == ws_dir
            && *cproj == proj.path
        {
            return std::rc::Rc::clone(cached);
        }
        let mut out = HashSet::new();
        for (k, m) in sess.messages.iter().enumerate() {
            if let Msg::Tool {
                name,
                input,
                is_error: false,
                ..
            } = m
                && is_edit_tool(name)
            {
                for f in &self.facts(sid, k, name, input).files {
                    let rel = rel_to_workspace(Path::new(f), &ws_dir, &proj.path);
                    if !rel.is_empty() {
                        out.insert(rel);
                    }
                }
            }
        }
        let rc = std::rc::Rc::new(out);
        self.ws.changes.session_touched_cache = Some((
            sid,
            sess.rev,
            ws_dir,
            proj.path.clone(),
            std::rc::Rc::clone(&rc),
        ));
        rc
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
            std::rc::Rc::default()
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
                if ws_toggle_pill(
                    ui,
                    &p,
                    ("Sessão", FontId::proportional(theme::FS_CAPTION)),
                    Vec2::new(58.0, theme::BUTTON_HEIGHT_SM),
                    (sess_on, p.accent),
                    "Mostrar apenas arquivos editados nesta sessão",
                ) {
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
            let (tot_add, tot_del) = filtered.iter().fold((0usize, 0usize), |(a, d), c| {
                c.lines.map_or((a, d), |(ca, cd)| (a + ca, d + cd))
            });
            ui.horizontal(|ui| {
                let count_txt = if !q.is_empty() || this.ws.changes.session_only {
                    format!(
                        "{} de {}",
                        filtered.len(),
                        plural(changes.len(), "arquivo", "arquivos")
                    )
                } else {
                    plural(changes.len(), "arquivo alterado", "arquivos alterados")
                };
                ui.label(
                    RichText::new(count_txt)
                        .size(theme::FS_CAPTION)
                        .color(p.text3),
                );
                if tot_add > 0 || tot_del > 0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if tot_del > 0 {
                            ui.label(
                                RichText::new(format!("−{tot_del}"))
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.danger),
                            );
                        }
                        if tot_add > 0 {
                            ui.label(
                                RichText::new(format!("+{tot_add}"))
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.success),
                            );
                        }
                    });
                }
            });
            ui.add_space(theme::SPACE_XS);
            if filtered.is_empty() {
                let msg = if this.ws.changes.session_only && q.is_empty() {
                    "Nenhum arquivo desta sessão está modificado."
                } else {
                    "Nenhuma mudança com esse filtro."
                };
                empty_note(ui, &p, "⌕", msg);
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
                StageAll(Vec<String>),
                UnstageAll(Vec<String>),
                DiscardAsk(String),
                DiscardConfirm(String, bool),
            }
            let mut git_act: Option<FileGitAct> = None;
            let mut batch_act: Option<FileGitAct> = None;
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
                        let active = visible
                            && (confirm
                                || ui.rect_contains_pointer(at)
                                || focused.is_some_and(|f| f == id.with(0) || f == id.with(1)));
                        let ask_w = if confirm {
                            plain_width(
                                ui.painter(),
                                DISCARD_ASK,
                                FontId::proportional(theme::FS_CAPTION),
                            ) + 2.0 * theme::SPACE_S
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
                    let group_header = |ui: &mut Ui,
                                        title: &str,
                                        count: usize,
                                        dot_c: Color32,
                                        act_lbl: &str|
                     -> bool {
                        let mut clicked = false;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 3.0, dot_c);
                            ui.label(
                                RichText::new(title)
                                    .font(theme::medium(theme::FS_CAPTION))
                                    .color(p.ink),
                            );
                            ws_status_pill(ui, &count.to_string(), dot_c, true);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let btn = ui.add(
                                    egui::Label::new(
                                        RichText::new(act_lbl)
                                            .size(theme::FS_CAPTION)
                                            .color(p.text3),
                                    )
                                    .sense(Sense::click()),
                                );
                                if hand(btn).clicked() {
                                    clicked = true;
                                }
                            });
                        });
                        clicked
                    };
                    if has_staged {
                        if group_header(
                            ui,
                            "Preparadas",
                            staged_items.len(),
                            p.success,
                            "Tirar todas",
                        ) {
                            batch_act = Some(FileGitAct::UnstageAll(
                                staged_items.iter().map(|c| c.path.clone()).collect(),
                            ));
                        }
                        for c in &staged_items {
                            change_row(ui, c, true);
                        }
                        if !unstaged_items.is_empty() {
                            ui.add_space(theme::SPACE_M);
                        }
                    }
                    if !unstaged_items.is_empty() {
                        if group_header(
                            ui,
                            "Alterações",
                            unstaged_items.len(),
                            p.warning,
                            "Preparar todas",
                        ) {
                            batch_act = Some(FileGitAct::StageAll(
                                unstaged_items.iter().map(|c| c.path.clone()).collect(),
                            ));
                        }
                        for c in &unstaged_items {
                            change_row(ui, c, false);
                        }
                    }
                });
            scroll_fades(ui, &out, p.sidebar);
            if git_act.is_none() {
                git_act = batch_act;
            }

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
                    FileGitAct::StageAll(files) => {
                        this.ws.changes.discard_confirm = None;
                        workspace::git_stage_files(&ws_dir, &files).map(|()| None)
                    }
                    FileGitAct::UnstageAll(files) => {
                        this.ws.changes.discard_confirm = None;
                        workspace::git_unstage_files(&ws_dir, &files).map(|()| None)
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
                this.invalidate_ws_caches(true, false);
                if let Some(f) = this.ws.diff.file.clone() {
                    this.load_diff(ui.ctx(), proj, f, this.ws.diff.staged);
                }
            }

            if has_staged {
                ui.add_space(theme::SPACE_S);
                let commit_id = Id::unique("ws-commit-msg");
                let focused = ui.memory(|m| m.has_focus(commit_id));
                let focus_t = anim(ui, commit_id.with("f"), focused);
                let border_c = p
                    .border
                    .lerp_to_gamma(p.accent.gamma_multiply(0.75), focus_t);
                card(
                    ui,
                    if p.dark { p.surface } else { p.raised },
                    border_c,
                    theme::RADIUS_M,
                    Margin {
                        left: 10,
                        right: 6,
                        top: 6,
                        bottom: 6,
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Commit · {}",
                                    plural(staged_items.len(), "preparado", "preparados")
                                ))
                                .size(theme::FS_CAPTION)
                                .color(p.text3),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("⌘↵")
                                        .font(FontId::monospace(theme::MONO_SMALL))
                                        .color(p.text3),
                                );
                            });
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                            let committing = this.ws.changes.commit_rx.is_busy();
                            let has_msg = !this.ws.changes.commit_msg.trim().is_empty();
                            let mut do_commit = if committing {
                                spinner_inline(ui, &p);
                                false
                            } else {
                                Btn::new("Commit", Kind::Primary)
                                    .small()
                                    .enabled(has_msg)
                                    .show(ui, &p)
                                    .clicked()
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
                                    .id(commit_id)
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
                                && has_msg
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
                    },
                );
            }
        };
        ws_split_pane(
            self,
            ui,
            &p,
            self.ws.diff.file.is_some(),
            ("⇄", "Escolha um arquivo para ver o que mudou."),
            list,
            |this, ui, back| this.diff_pane(ui, proj, back),
        );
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
        let hunk_indices: Vec<usize> = self
            .ws
            .diff
            .diff
            .as_ref()
            .map(|d| {
                d.lines
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| (l.kind == workspace::DiffKind::Hunk).then_some(i))
                    .collect()
            })
            .unwrap_or_default();
        let (mut copied, mut open_in_files, mut went_back) = (false, false, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_S;
            if self.ws_back_clicked(ui, &p, back, "Voltar às mudanças (Esc)") {
                self.clear_diff_state();
                went_back = true;
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_XXS;
                let dots = icon_button(ui, "⋯", "Mais opções", &p);
                egui::Popup::menu(&dots).show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    let wrap_lbl = if self.ws.code_wrap {
                        "Rolar linhas longas"
                    } else {
                        "Quebrar linhas longas"
                    };
                    if menu_item(ui, &p, "☰", wrap_lbl, "").clicked() {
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
                    egui::Frame::new()
                        .fill(if p.dark { p.surface } else { p.raised })
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(theme::RADIUS_S))
                        .inner_margin(Margin::symmetric(4, 0))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if bar_icon(ui, "↓", "Próximo bloco alterado", &p).clicked() {
                                self.ws.diff.hunk_idx =
                                    (self.ws.diff.hunk_idx + 1) % hunk_indices.len();
                                self.ws.diff.scroll_to_hunk =
                                    Some(hunk_indices[self.ws.diff.hunk_idx]);
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{}/{}",
                                    self.ws.diff.hunk_idx + 1,
                                    hunk_indices.len()
                                ))
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.text2),
                            );
                            if bar_icon(ui, "↑", "Bloco alterado anterior", &p).clicked() {
                                self.ws.diff.hunk_idx = if self.ws.diff.hunk_idx == 0 {
                                    hunk_indices.len() - 1
                                } else {
                                    self.ws.diff.hunk_idx - 1
                                };
                                self.ws.diff.scroll_to_hunk =
                                    Some(hunk_indices[self.ws.diff.hunk_idx]);
                            }
                        });
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                    ws_split_path_header(ui, &p, &file);
                    if staged {
                        ws_status_pill(ui, "Preparado", p.success, false);
                    }
                    if let Ok(d) = &self.ws.diff.diff
                        && !d.lines.is_empty()
                    {
                        if d.added > 0 {
                            ws_status_pill(ui, &format!("+{}", d.added), p.success, true);
                        }
                        if d.removed > 0 {
                            ws_status_pill(ui, &format!("−{}", d.removed), p.danger, true);
                        }
                        if d.truncated {
                            ui.label(
                                RichText::new("(parcial)")
                                    .size(theme::FS_CAPTION)
                                    .color(p.text3),
                            )
                            .on_hover_text("Diff grande demais; apenas o início é exibido.");
                        }
                    }
                });
            });
        });
        if went_back {
            return;
        }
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
            self.ws
                .diff
                .diff
                .as_ref()
                .ok()
                .and_then(|d| self.review.take_jump(&file, staged, &d.lines))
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
            Ok(d) => {
                let mut act = None;
                egui::Frame::new()
                    .fill(p.code_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_M))
                    .inner_margin(Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        act = diff_view(
                            ui,
                            &p,
                            &d.lines,
                            path_lang(Path::new(&file)),
                            self.ws.code_wrap,
                            staged,
                            scroll_to,
                            rev_sid.map(|sid| (&mut self.review, sid, rev_scope, file.as_str())),
                        );
                    });
                act
            }
            Err(note) => {
                empty_note(ui, &p, "⇄", note.lines().next().unwrap_or(""));
                None
            }
        };
        if let Some((line_idx, act)) = hunk_act
            && let Ok(d) = &self.ws.diff.diff
            && let Some(patch) = workspace::build_hunk_patch_for_diff(&file, d, line_idx)
        {
            let (to_index, reverse) = match act {
                HunkAct::Stage => (true, false),
                HunkAct::Unstage => (true, true),
                HunkAct::Revert => (false, true),
            };
            if self
                .toast_result(workspace::git_apply_hunk(
                    &ws_dir, &patch, to_index, reverse,
                ))
                .is_some()
            {
                self.invalidate_ws_caches(true, false);
                self.load_diff(ui.ctx(), proj, file, staged);
            }
        }
    }

    /// Remove sessões PTY abertas quando a pasta efetiva da sessão ou do projeto mudou.
    pub(in crate::app) fn ensure_terminal_cwd(&mut self, pid: u64, ws_dir: &std::path::Path) {
        if self
            .term
            .sessions
            .get(&pid)
            .is_some_and(|list| list.iter().any(|s| s.cwd != ws_dir))
        {
            self.term.sessions.remove(&pid);
            self.term.active.remove(&pid);
        }
    }

    pub(in crate::app) fn terminal_tab(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
        let ws_dir = self.active_workspace_dir(proj);
        self.ensure_terminal_cwd(proj.id, &ws_dir);
        if !self.term.errors.contains_key(&proj.id) {
            self.ensure_terminal_session(proj.id, &ws_dir);
        }
        if let Some(err) = self.term.errors.get(&proj.id).cloned() {
            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("Não foi possível abrir o terminal")
                        .font(theme::medium(theme::FS_UI))
                        .color(p.danger),
                );
                wrap_label(
                    ui,
                    &err,
                    FontId::proportional(theme::FS_SMALL),
                    p.text2,
                    false,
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
        let scripts = self
            .term
            .scripts_cache
            .scripts_for_throttled(&ws_dir)
            .to_vec();
        let local_urls = self
            .term
            .sessions
            .get_mut(&proj.id)
            .and_then(|list| list.get_mut(active_idx))
            .map(|s| s.local_urls().to_vec())
            .unwrap_or_default();
        let (mut switch_to, mut close_idx, mut add_tab, mut run_script, mut head) =
            (None, None, false, None, None);
        let alive = tab_meta.get(active_idx).is_some_and(|(_, alive)| *alive);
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
                                    if menu_item(ui, &p, ">_", &sc.name, sc.source)
                                        .on_hover_text(&sc.run)
                                        .clicked()
                                    {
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
                            if ws_filter_pill(
                                ui,
                                &p,
                                (
                                    &format!("↗ {}", elide_chars(short, 28)),
                                    FontId::monospace(theme::MONO_SMALL),
                                ),
                                Vec2::new(0.0, theme::BUTTON_HEIGHT_SM),
                                (
                                    p.info,
                                    p.info.gamma_multiply(0.12),
                                    p.info.gamma_multiply(0.36),
                                ),
                                None,
                                &format!("Abrir {url} no navegador"),
                            ) {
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
            && let Some(session) = self
                .term
                .sessions
                .get_mut(&proj.id)
                .and_then(|t| t.get_mut(cur_idx))
        {
            session.queue_text(format!("{cmd}\r"));
            self.ws.focus_term = true;
        }
        let focus = std::mem::take(&mut self.ws.focus_term) || head == Some(TermHead::Clear);
        let action = if let Some(session) = self
            .term
            .sessions
            .get_mut(&proj.id)
            .and_then(|t| t.get_mut(cur_idx))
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
                self.toast_with("Copiado.", ToastIcon::Ok, None)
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
        let cwd = self.run_cwd(&s);
        let tel = cwd.as_deref().and_then(|c| {
            let key = s
                .agent_session
                .as_deref()
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|| std::borrow::Cow::Owned(format!("__local_{sid}")));
            crate::slim::context_telemetry_snapshot(c, &key)
        });
        let (used, window) = tel
            .as_ref()
            .filter(|t| t.context_window_tokens > 0)
            .map(|t| (t.estimated_tokens, t.context_window_tokens))
            .unwrap_or(s.context);
        let (cache_read, cache_write, uncached) = tel.as_ref().map_or((0, 0, 0), |t| {
            (
                t.cache_read_tokens,
                t.cache_write_tokens,
                t.uncached_input_tokens,
            )
        });
        let (mut do_compact, mut do_undo_rewind) = (false, false);
        let (mut mem_add, mut mem_remove): (
            Option<(slim_core::memory::MemoryKind, String)>,
            Option<String>,
        ) = (None, None);
        let busy = self.busy(sid);
        let can_undo_rewind = !busy && cwd.as_deref().is_some_and(crate::slim::has_undo_rewind);
        if let Some((loaded_cwd, entries)) = self.ws.memory.rx.poll() {
            self.ws.memory.cache = Some((loaded_cwd, Instant::now(), entries));
        }
        let mem_entries: std::sync::Arc<[slim_core::memory::MemoryEntry]> =
            if let Some(cwd_path) = cwd.as_deref() {
                let fresh = self
                    .ws
                    .memory
                    .cache
                    .as_ref()
                    .is_some_and(|(cached_cwd, at, _)| {
                        cached_cwd == cwd_path && at.elapsed() < Duration::from_secs(2)
                    });
                if !fresh && !self.ws.memory.rx.is_busy() {
                    let dir = cwd_path.to_path_buf();
                    self.ws.memory.rx.spawn(ui.ctx(), move || {
                        let loaded = slim_core::memory::load_project_memory(&dir);
                        (dir, std::sync::Arc::from(loaded.entries))
                    });
                }
                self.ws
                    .memory
                    .cache
                    .as_ref()
                    .filter(|(cached_cwd, _, _)| cached_cwd == cwd_path)
                    .map(|(_, _, entries)| std::sync::Arc::clone(entries))
                    .unwrap_or_else(|| std::sync::Arc::from([]))
            } else {
                std::sync::Arc::from([])
            };

        let ctx_header = |ui: &mut Ui, title: &str, right: Option<(String, Color32)>| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .font(theme::medium(theme::FS_SMALL))
                        .color(p.ink),
                );
                if let Some((txt, col)) = right {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(txt)
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(col),
                        );
                    });
                }
            });
        };

        let ctx_scroll = egui::ScrollArea::vertical()
            .id_salt(("context-tab", sid))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                // 1. Cartão: Janela de contexto + barra animada com marcador de auto-compact + ações.
                ws_section_card(ui, &p, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let pct_f = if window > 0 {
                        ((used as f64 / window as f64) * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    };
                    let bar_c = if window > 0 {
                        context_color(context_pct(used, window), p.accent, &p)
                    } else {
                        p.text3
                    };
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new("Janela de contexto")
                                    .font(theme::semibold(theme::FS_SMALL))
                                    .color(p.ink),
                            );
                            if let Some(t) = &tel
                                && (!t.provider.is_empty() || !t.model.is_empty())
                            {
                                let meta = match (t.provider.is_empty(), t.model.is_empty()) {
                                    (false, false) => format!("{} · {}", t.provider, t.model),
                                    (false, true) => t.provider.clone(),
                                    _ => t.model.clone(),
                                };
                                ui.label(
                                    RichText::new(meta)
                                        .size(theme::FS_CAPTION)
                                        .color(p.text3),
                                );
                            }
                        });
                        if window > 0 {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{pct_f:.0}%"))
                                        .font(theme::semibold(theme::FS_TITLE))
                                        .color(bar_c),
                                );
                            });
                        }
                    });

                    if window > 0 {
                        let target_frac = (used as f32 / window as f32).clamp(0.0, 1.0);
                        let shown_frac = ease_to(
                            ui.ctx(),
                            Id::unique(("ctx-bar-frac", sid)),
                            target_frac,
                            theme::MOTION_MOVE,
                        );
                        let auto_pct =
                            self.session_auto_compact_pct(Some(sid), s.project_id, window);
                        let (bar_r, bar_resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 9.0),
                            Sense::hover(),
                        );
                        rect_box(
                            ui.painter(),
                            bar_r,
                            theme::RADIUS_FULL,
                            p.hover,
                            Stroke::new(1.0, p.border),
                        );
                        let fill_w = (bar_r.width() * shown_frac)
                            .max(if used > 0 { 6.0 } else { 0.0 })
                            .min(bar_r.width());
                        if fill_w > 0.0 {
                            rect_fill(
                                ui.painter(),
                                egui::Rect::from_min_size(
                                    bar_r.min,
                                    Vec2::new(fill_w, bar_r.height()),
                                ),
                                theme::RADIUS_FULL,
                                bar_c,
                            );
                        }
                        if let Some(auto_frac) = auto_compact_tick_frac(auto_pct) {
                            // Marcador visual da linha de auto-compact diretamente na trilha.
                            let mark_x = bar_r.left() + bar_r.width() * auto_frac;
                            ui.painter().line_segment(
                                [
                                    egui::pos2(mark_x, bar_r.top() - 1.5),
                                    egui::pos2(mark_x, bar_r.bottom() + 1.5),
                                ],
                                Stroke::new(1.5, p.text3),
                            );
                        }
                        let _ = bar_resp.on_hover_text(format!(
                            "{} de {} tokens ({pct_f:.1}%)\n{}",
                            agent::int_br(used),
                            agent::int_br(window),
                            auto_compact_status_text(auto_pct),
                        ));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} / {} tokens",
                                    agent::int_br(used),
                                    agent::int_br(window)
                                ))
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.text2),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let auto_label = if auto_pct == 0 {
                                    "Compactação automática desativada".to_string()
                                } else {
                                    format!("Auto-compact em {auto_pct}%")
                                };
                                ui.label(
                                    RichText::new(auto_label)
                                        .size(theme::FS_CAPTION)
                                        .color(p.text3),
                                );
                            });
                        });
                        if tel.as_ref().is_some_and(|t| t.speculative_ready) {
                            ui.horizontal(|ui| {
                                ws_status_pill(ui, "Resumo pré-calculado pronto", p.success, false);
                            });
                        }
                    } else {
                        ui.label(
                            RichText::new("Aguardando a primeira chamada ao provedor nesta sessão.")
                                .size(theme::FS_SMALL)
                                .color(p.text2),
                        );
                    }

                    if let Some(t) = &tel
                        && let Some((before, after, ms)) = t.last_compaction
                    {
                        ui.label(
                            RichText::new(format!(
                                "Última compactação: {} → {} tokens ({ms} ms)",
                                agent::int_br(before),
                                agent::int_br(after)
                            ))
                            .font(FontId::monospace(theme::MONO_SMALL))
                            .color(p.text3),
                        );
                    }

                    let (div_r, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().hline(div_r.x_range(), div_r.center().y, Stroke::new(1.0, p.border));

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let can_compact_now = self.slim_session(sid).is_some()
                            && !self.waiting_held.contains_key(&sid)
                            && !self.compacting.contains(&sid);
                        if Btn::new("Compactar conversa (/compact)", Kind::Secondary)
                            .small()
                            .enabled(can_compact_now)
                            .show(ui, &p)
                            .clicked()
                        {
                            do_compact = true;
                        }
                        if can_undo_rewind
                            && Btn::new("Desfazer rewind", Kind::Secondary)
                                .small()
                                .show(ui, &p)
                                .clicked()
                        {
                            do_undo_rewind = true;
                        }
                    });
                });

                // 2. Cartão: Composição do prompt (barra empilhada animada + legenda tabular).
                if let Some(t) = &tel {
                    let total_b =
                        t.system_bytes + t.tool_schema_bytes + t.history_bytes + t.tool_result_bytes;
                    if total_b > 0 {
                        ws_section_card(ui, &p, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ctx_header(
                                ui,
                                "Composição do prompt",
                                Some((fmt_size(total_b), p.text2)),
                            );
                            let segments = [
                                ("Sistema", t.system_bytes, p.info),
                                ("Ferramentas", t.tool_schema_bytes, theme::hue(6, &p)),
                                ("Histórico", t.history_bytes, p.success),
                                ("Saídas de tools", t.tool_result_bytes, p.warning),
                            ];
                            let active_count = segments.iter().filter(|(_, b, _)| *b > 0).count();
                            let gap = 2.0;
                            let (bar_r, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 8.0),
                                Sense::hover(),
                            );
                            rect_fill(ui.painter(), bar_r, theme::RADIUS_FULL, p.hover);
                            let usable_w =
                                (bar_r.width() - gap * active_count.saturating_sub(1) as f32).max(0.0);
                            let mut x = bar_r.left();
                            let mut painted = 0usize;
                            for (k, (label, bytes, color)) in segments.iter().enumerate() {
                                if *bytes == 0 {
                                    continue;
                                }
                                painted += 1;
                                let target_frac = *bytes as f32 / total_b as f32;
                                let frac = ease_to(
                                    ui.ctx(),
                                    Id::unique(("ctx-comp-seg", sid, k)),
                                    target_frac,
                                    theme::MOTION_MOVE,
                                );
                                let w = if painted == active_count {
                                    (bar_r.right() - x).max(0.0)
                                } else {
                                    (usable_w * frac).max(3.0).min((bar_r.right() - x).max(0.0))
                                };
                                let seg_r = egui::Rect::from_min_size(
                                    egui::pos2(x, bar_r.top()),
                                    Vec2::new(w, bar_r.height()),
                                );
                                let cr = CornerRadius {
                                    nw: if painted == 1 { theme::RADIUS_XS } else { 1 },
                                    sw: if painted == 1 { theme::RADIUS_XS } else { 1 },
                                    ne: if painted == active_count { theme::RADIUS_XS } else { 1 },
                                    se: if painted == active_count { theme::RADIUS_XS } else { 1 },
                                };
                                ui.painter().rect_filled(seg_r, cr, *color);
                                let pct = (*bytes as f64 / total_b as f64) * 100.0;
                                let _ = ui
                                    .interact(seg_r, Id::unique(("ctx-seg-tip", sid, k)), Sense::hover())
                                    .on_hover_text(format!("{label}: {} ({pct:.1}%)", fmt_size(*bytes)));
                                x += w + gap;
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for (label, bytes, color) in segments {
                                    let pct = (bytes as f64 / total_b as f64) * 100.0;
                                    ui.horizontal(|ui| {
                                        let (dot, _) =
                                            ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                        ui.painter().circle_filled(dot.center(), 3.5, color);
                                        ui.label(
                                            RichText::new(label)
                                                .size(theme::FS_SMALL)
                                                .color(p.text2),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!("{pct:>3.0}%"))
                                                    .font(FontId::monospace(theme::MONO_SMALL))
                                                    .color(p.text3),
                                            );
                                            ui.label(
                                                RichText::new(fmt_size(bytes))
                                                    .font(FontId::monospace(theme::MONO_SMALL))
                                                    .color(p.text2),
                                            );
                                        });
                                    });
                                }
                            });
                        });
                    }
                }

                // 3. Cartão: Prompt cache (grade KPI de 3 colunas + Detalhes animados).
                ws_section_card(ui, &p, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let last_hit = tel
                        .as_ref()
                        .and_then(crate::slim::ContextTelemetry::last_cache_hit_pct);
                    let sess_hit = tel
                        .as_ref()
                        .and_then(crate::slim::ContextTelemetry::cache_hit_pct);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Prompt cache")
                                .font(theme::semibold(theme::FS_SMALL))
                                .color(p.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            match (last_hit, sess_hit) {
                                (Some(last), Some(sess)) if last != sess => {
                                    let tone = if last >= 60 { p.success } else { p.warning };
                                    ws_status_pill(
                                        ui,
                                        &format!("última {last}% · sessão {sess}%"),
                                        tone,
                                        true,
                                    );
                                }
                                (Some(pct), _) | (None, Some(pct)) => {
                                    let tone = if pct >= 60 { p.success } else { p.warning };
                                    ws_status_pill(ui, &format!("{pct}% hit"), tone, true);
                                }
                                (None, None) => {
                                    ws_status_pill(ui, "Sem leituras", p.text3, false);
                                }
                            }
                        });
                    });

                    // Grade de 3 métricas tabulares separadas por linhas sutis.
                    let kpis = [
                        (
                            "Leitura",
                            agent::int_br(cache_read),
                            if cache_read > 0 { p.success } else { p.ink },
                        ),
                        ("Escrita", agent::int_br(cache_write), p.ink),
                        ("Sem cache", agent::int_br(uncached), p.text2),
                    ];
                    let total_w = ui.available_width();
                    let col_w = ((total_w - 2.0) / 3.0).max(52.0);
                    let (grid_r, _) =
                        ui.allocate_exact_size(Vec2::new(total_w, 46.0), Sense::hover());
                    rect_box(
                        ui.painter(),
                        grid_r,
                        theme::RADIUS_S,
                        if p.dark {
                            p.highlight.gamma_multiply(0.75)
                        } else {
                            p.surface
                        },
                        Stroke::new(1.0, p.border),
                    );
                    for (idx, (lbl, val, val_c)) in kpis.iter().enumerate() {
                        let x0 = grid_r.left() + idx as f32 * col_w;
                        if idx > 0 {
                            ui.painter().vline(
                                x0,
                                (grid_r.top() + 8.0)..=(grid_r.bottom() - 8.0),
                                Stroke::new(1.0, p.border),
                            );
                        }
                        paint_text(
                            ui.painter(),
                            egui::pos2(x0 + 10.0, grid_r.top() + 14.0),
                            egui::Align2::LEFT_CENTER,
                            lbl,
                            FontId::proportional(theme::FS_CAPTION),
                            p.text3,
                        );
                        paint_text(
                            ui.painter(),
                            egui::pos2(x0 + 10.0, grid_r.bottom() - 14.0),
                            egui::Align2::LEFT_CENTER,
                            val,
                            FontId::monospace(theme::MONO),
                            *val_c,
                        );
                    }

                    let det_id = Id::unique(("ctx-detalhes", sid));
                    let det_open = details_toggle(ui, &p, det_id, "Detalhes técnicos");
                    eased_collapse(ui, det_id.with("body"), det_open, |ui| {
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let persisted_sub =
                                self.store.session(sid).map_or(0, |s| s.subagent_tokens);
                            let live_sub = tel
                                .as_ref()
                                .map_or(0, crate::slim::ContextTelemetry::total_subagent_tokens);
                            let synced_sub =
                                self.ui_state(sid).map_or(0, |u| u.live_subagent_synced);
                            let sub_delta = if live_sub >= synced_sub {
                                live_sub - synced_sub
                            } else {
                                live_sub
                            };
                            let st = persisted_sub.saturating_add(sub_delta);
                            if st > 0 {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Subagentes (tokens)")
                                            .size(theme::FS_CAPTION)
                                            .color(p.text3),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(agent::int_br(st))
                                                .font(FontId::monospace(theme::MONO_SMALL))
                                                .color(p.text2),
                                        );
                                    });
                                });
                            }
                            if let Some(w) = tel
                                .as_ref()
                                .map(crate::slim::ContextTelemetry::weighted_tokens)
                                .filter(|w| *w > 0)
                            {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Orçamento ponderado")
                                            .size(theme::FS_CAPTION)
                                            .color(p.text3),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("{} equiv.", agent::int_br(w)))
                                                .font(FontId::monospace(theme::MONO_SMALL))
                                                .color(p.text2),
                                        );
                                    });
                                });
                            }
                            let idx_stats = match &self.ws.idx_stats_cache {
                                Some((at, cached)) if at.elapsed() < Duration::from_secs(1) => {
                                    *cached
                                }
                                _ => {
                                    let fresh = slim_core::project_index::aggregate_stats();
                                    self.ws.idx_stats_cache = Some((Instant::now(), fresh));
                                    fresh
                                }
                            };
                            let (mcp_hits, _) = slim_core::mcp::read_only_cache_stats();
                            let l4_stats = slim_core::cache_db::global_stats();
                            for (lbl, val) in [
                                ("Índice Slab (hits)", idx_stats.slab_hits),
                                ("Trigramas (docs)", idx_stats.trigram_docs as u64),
                                ("MCP leitura (hits)", mcp_hits),
                                ("Cache L4 provedor", l4_stats.provider_l4_hits),
                                ("Validações em cache", l4_stats.validation_hits),
                            ] {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(lbl)
                                            .size(theme::FS_CAPTION)
                                            .color(p.text3),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(agent::int_br(val))
                                                .font(FontId::monospace(theme::MONO_SMALL))
                                                .color(p.text2),
                                        );
                                    });
                                });
                            }
                        });
                    });
                });

                // Alerta de drift de cache (se houver).
                if let Some(t) = &tel
                    && let Some(drift) = &t.drift
                {
                    card(
                        ui,
                        p.warning.gamma_multiply(0.10),
                        p.warning.gamma_multiply(0.45),
                        theme::RADIUS_M,
                        Margin::symmetric(12, 10),
                        |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                let suffix = if t.drift_count > 1 {
                                    format!(" · {} ocorrências", t.drift_count)
                                } else {
                                    String::new()
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "Drift de cache detectado ({}% hit{suffix})",
                                        drift.hit_ratio_pct
                                    ))
                                    .font(theme::medium(theme::FS_SMALL))
                                    .color(p.warning),
                                );
                                if !drift.cause.is_empty() {
                                    let rem = if drift.cause == "provider_eviction_or_ttl_expired" {
                                        " (keep-alive automático ativado)"
                                    } else {
                                        ""
                                    };
                                    wrap_label(
                                        ui,
                                        &format!("{}{rem}", drift.cause),
                                        FontId::proportional(theme::FS_CAPTION),
                                        p.text2,
                                        false,
                                    );
                                }
                            });
                        },
                    );
                }

                // 4. Cartão: Memória do projeto (sem sobreposição, chips semânticos e entrada composta).
                if cwd.is_some() {
                    ws_section_card(ui, &p, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ctx_header(
                            ui,
                            "Memória do projeto",
                            Some((
                                format!(
                                    "{}/{}",
                                    mem_entries.len(),
                                    slim_core::memory::MAX_MEMORY_ENTRIES
                                ),
                                p.text3,
                            )),
                        );
                        if mem_entries.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Nenhuma nota durável salva neste projeto. Use /memory add ou adicione abaixo.",
                                )
                                .size(theme::FS_CAPTION)
                                .color(p.text3),
                            );
                        } else {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                for entry in mem_entries.iter() {
                                    let kind_c = memory_kind_color(entry.kind, &p);
                                    let is_cmd =
                                        entry.kind == slim_core::memory::MemoryKind::Command;
                                    let row_id = Id::unique(("ws-mem-row", entry.id.as_str()));
                                    let hovered_prev = ui
                                        .data(|d| d.get_temp::<bool>(row_id.with("h")))
                                        .unwrap_or(false);
                                    let h = anim(ui, row_id.with("ha"), hovered_prev);
                                    let row_bg = if p.dark {
                                        p.highlight.lerp_to_gamma(p.raised, 0.35 * h)
                                    } else {
                                        p.surface.lerp_to_gamma(p.highlight, 0.45 * h)
                                    };
                                    let row_border =
                                        p.border.lerp_to_gamma(p.border_strong, 0.55 * h);
                                    let frame_resp = egui::Frame::new()
                                        .fill(row_bg)
                                        .stroke(Stroke::new(1.0, row_border))
                                        .corner_radius(CornerRadius::same(theme::RADIUS_S))
                                        .inner_margin(Margin {
                                            left: 8,
                                            right: 4,
                                            top: 6,
                                            bottom: 6,
                                        })
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            // Reserva primeiro o botão de remover à direita para impedir colisão com textos longos.
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Min),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    if bar_icon(ui, "✕", "Remover memória", &p)
                                                        .clicked()
                                                    {
                                                        mem_remove = Some(entry.id.clone());
                                                    }
                                                    ui.with_layout(
                                                        Layout::top_down(Align::Min),
                                                        |ui| {
                                                            ui.set_width(
                                                                ui.available_width().max(40.0),
                                                            );
                                                            ui.spacing_mut().item_spacing.y = 4.0;
                                                            ws_status_pill(
                                                                ui,
                                                                entry.kind.label_pt(),
                                                                kind_c,
                                                                false,
                                                            );
                                                            let txt_font = if is_cmd {
                                                                FontId::monospace(theme::MONO_SMALL)
                                                            } else {
                                                                FontId::proportional(theme::FS_SMALL)
                                                            };
                                                            let txt_col = if is_cmd {
                                                                p.ink
                                                            } else {
                                                                p.text2
                                                            };
                                                            wrap_label(
                                                                ui,
                                                                &entry.text,
                                                                txt_font,
                                                                txt_col,
                                                                false,
                                                            );
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    let now_hovered = ui.rect_contains_pointer(frame_resp.response.rect);
                                    set_temp(ui.ctx(), row_id.with("h"), now_hovered);
                                }
                            });
                        }

                        // Campo composto de nova memória com altura fixa e borda de foco animada.
                        let mem_input_id = Id::unique(("ws-mem-input", sid));
                        let mem_focused = ui.memory(|m| m.has_focus(mem_input_id));
                        let mem_focus_t = anim(ui, mem_input_id.with("f"), mem_focused);
                        let mem_border = p
                            .border
                            .lerp_to_gamma(p.accent.gamma_multiply(0.75), mem_focus_t);
                        let kind_c = memory_kind_color(self.ws.memory.kind, &p);
                        egui::Frame::new()
                            .fill(p.raised)
                            .stroke(Stroke::new(1.0, mem_border))
                            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                            .inner_margin(Margin {
                                left: 5,
                                right: 4,
                                top: 4,
                                bottom: 4,
                            })
                            .show(ui, |ui| {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT_SM),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let ready = !self.ws.memory.input.trim().is_empty();
                                        let save_clicked = Btn::new("Salvar", Kind::Primary)
                                            .small()
                                            .enabled(ready)
                                            .show(ui, &p)
                                            .clicked();
                                        let mut enter = false;
                                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let kind_lbl =
                                                format!("{} ⌄", self.ws.memory.kind.label_pt());
                                            if ws_filter_pill(
                                                ui,
                                                &p,
                                                (&kind_lbl, theme::medium(theme::FS_CAPTION)),
                                                Vec2::new(0.0, 24.0),
                                                (
                                                    kind_c,
                                                    kind_c.gamma_multiply(0.14),
                                                    kind_c.gamma_multiply(0.35),
                                                ),
                                                None,
                                                "Clique para alternar o tipo da memória",
                                            ) {
                                                let all = slim_core::memory::MemoryKind::ALL;
                                                let idx = all
                                                    .iter()
                                                    .position(|k| *k == self.ws.memory.kind)
                                                    .unwrap_or(0);
                                                self.ws.memory.kind = all[(idx + 1) % all.len()];
                                            }
                                            let resp = ui.add(
                                                TextEdit::singleline(&mut self.ws.memory.input)
                                                    .id(mem_input_id)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(ui.available_width().max(60.0))
                                                    .min_size(Vec2::new(0.0, 24.0))
                                                    .align(egui::Align2::LEFT_CENTER)
                                                    .font(FontId::proportional(theme::FS_SMALL))
                                                    .hint_text(
                                                        RichText::new(
                                                            "Regra ou comando do projeto…",
                                                        )
                                                        .font(FontId::proportional(theme::FS_SMALL))
                                                        .color(p.text3),
                                                    ),
                                            );
                                            enter = resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(Key::Enter));
                                        });
                                        if (save_clicked || enter) && ready {
                                            mem_add = Some((
                                                self.ws.memory.kind,
                                                std::mem::take(&mut self.ws.memory.input),
                                            ));
                                        }
                                    },
                                );
                            });
                    });
                }
            });
        scroll_fades(ui, &ctx_scroll, p.sidebar);

        drop(s);

        if do_compact {
            if self.runs.contains_key(&sid) {
                self.command_while_running(sid, COMPACT_COMMAND);
            } else if self.compact(sid, COMPACT_COMMAND.to_string(), String::new()) {
                self.queue_held.remove(&sid);
            }
        }
        if do_undo_rewind && let Some(cwd_path) = cwd.as_deref() {
            match crate::slim::undo_last_rewind(cwd_path) {
                Ok(sum) => {
                    self.invalidate_ws_caches(true, false);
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
                    self.ws.memory.rx.clear();
                    self.toast_with("Memória do projeto salva.", ToastIcon::Ok, None);
                }
                Err(err) => self.toast(err),
            }
        }
        if let Some(id) = mem_remove
            && let Some(cwd_path) = cwd.as_deref()
        {
            match slim_core::memory::remove_memory_entry(cwd_path, &id) {
                Ok(_) => {
                    self.ws.memory.cache = None;
                    self.ws.memory.rx.clear();
                }
                Err(err) => self.toast(err),
            }
        }
    }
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
    let max_pre = old.len().min(new.len());
    let prefix = (0..max_pre).take_while(|&i| old[i] == new[i]).count();
    let mut suffix = 0usize;
    while suffix + prefix < old.len()
        && suffix + prefix < new.len()
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    (prefix..new.len().saturating_sub(suffix)).collect()
}

pub(in crate::app) fn hunk_action_labels(staged: bool) -> &'static [&'static str] {
    if staged {
        &["− Tirar"]
    } else {
        &["↩ Reverter", "+ Preparar"]
    }
}

/// O pintor do texto de uma linha do diff. No cabeçalho de hunk ele corta antes das pílulas de ação.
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
        .map(|label| plain_width(&painter, label, font.clone()) + HUNK_PILL_PAD + HUNK_PILL_GAP)
        .sum();
    let mut clip = painter.clip_rect();
    clip.max.x = clip.max.x.min(r.right()) - HUNK_PILL_EDGE - pills - HUNK_PILL_GAP;
    painter.with_clip_rect(clip)
}

pub(in crate::app) fn hunk_action_id(hunk_idx: usize, tag: u8) -> Id {
    Id::unique(("diff-hunk-act", hunk_idx, tag))
}

pub(in crate::app) fn hunk_actions_shown(ui: &Ui, row_rect: egui::Rect, hunk_idx: usize) -> bool {
    ui.rect_contains_pointer(row_rect)
        || ui
            .memory(|m| m.focused())
            .is_some_and(|f| (0..3).any(|tag| f == hunk_action_id(hunk_idx, tag)))
}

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
    let vis = anim(ui, hunk_action_id(hunk_idx, 9), shown);
    let font = FontId::proportional(theme::FS_CAPTION);
    let labels = hunk_action_labels(staged);
    let visible_right = ui.clip_rect().right().min(row_rect.right()) - HUNK_PILL_EDGE;
    let btn_h = 18.0;
    let y = row_rect.center().y;
    let click_pill = |right_x: f32, label: &str, color: Color32, tag: u8| -> (f32, bool) {
        let g =
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), color.gamma_multiply(vis));
        let w = g.size().x + HUNK_PILL_PAD;
        let rect = egui::Rect::from_min_size(
            egui::pos2(right_x - w, y - btn_h / 2.0),
            Vec2::new(w, btn_h),
        );
        let resp = ui.interact(rect, hunk_action_id(hunk_idx, tag), Sense::click());
        ax_btn(&resp, label);
        if vis > 0.02 {
            let h = anim(ui, resp.id.with("h"), resp.hovered());
            let fill = p
                .raised
                .lerp_to_gamma(color.gamma_multiply(0.24), 0.15 + 0.55 * h)
                .gamma_multiply(vis);
            let border = p
                .border
                .lerp_to_gamma(color.gamma_multiply(0.6), 0.3 + 0.7 * h)
                .gamma_multiply(vis);
            rect_box(
                ui.painter(),
                pressed(ui, &resp, rect),
                theme::RADIUS_XS,
                fill,
                Stroke::new(1.0, border),
            );
            galley_mid_y(
                ui.painter(),
                rect.left() + HUNK_PILL_PAD / 2.0,
                rect.center().y,
                g,
                color.gamma_multiply(vis),
            );
            focus_ring(ui, &resp, rect, theme::RADIUS_XS, p);
        }
        (rect.left() - HUNK_PILL_GAP, hand(resp).clicked())
    };
    let specs: &[(&str, Color32, u8, HunkAct)] = if staged {
        &[(labels[0], p.text2, 0, HunkAct::Unstage)]
    } else {
        &[
            (labels[0], p.danger, 1, HunkAct::Revert),
            (labels[1], p.success, 2, HunkAct::Stage),
        ]
    };
    let mut rx = visible_right;
    for &(label, color, tag, act) in specs {
        let (next_x, clicked) = click_pill(rx, label, color, tag);
        if clicked {
            return Some((hunk_idx, act));
        }
        rx = next_x;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn show_wrap_viewport(
    ui: &mut Ui,
    p: &Palette,
    mut sa: egui::ScrollArea,
    cache_id: Id,
    len: usize,
    sig: u64,
    gutter_pad: f32,
    digit: f32,
    spacing_x: f32,
    scroll_to: Option<usize>,
    line_len: impl Fn(usize) -> usize,
    mut draw_row: impl FnMut(&mut Ui, usize, f32, f32) -> f32,
) {
    if let Some(target_idx) = scroll_to {
        let text_w = (ui.available_width() - gutter_pad).max(60.0);
        let mut cache = ui
            .data(|d| d.get_temp::<WrapRows>(cache_id))
            .unwrap_or_default();
        cache.prepare(len, sig, text_w, digit, &line_len);
        if let Some(&y) = cache.offsets.get(target_idx) {
            sa = sa.vertical_scroll_offset(y);
        }
        set_temp(ui.ctx(), cache_id, cache);
    }
    let out = sa.show_viewport(ui, |ui, vp| {
        ui.spacing_mut().item_spacing = Vec2::new(spacing_x, 0.0);
        let width = ui.available_width();
        let text_w = (width - gutter_pad).max(60.0);
        let mut cache = ui
            .data(|d| d.get_temp::<WrapRows>(cache_id))
            .unwrap_or_default();
        cache.prepare(len, sig, text_w, digit, &line_len);
        let range = cache.range(len, vp);
        if cache.offsets[range.start] > 0.0 {
            ui.allocate_space(Vec2::new(1.0, cache.offsets[range.start]));
        }
        let mut fixes = Vec::new();
        for i in range.clone() {
            let row_h = draw_row(ui, i, width, text_w);
            if (row_h - (cache.offsets[i + 1] - cache.offsets[i])).abs() > 0.5 {
                fixes.push((i, row_h));
            }
        }
        let rem = (cache.offsets[len] - cache.offsets[range.end]).max(0.0);
        if rem > 0.0 {
            ui.allocate_space(Vec2::new(1.0, rem));
        }
        cache.apply_fixes(&fixes);
        set_temp(ui.ctx(), cache_id, cache);
    });
    scroll_fades(ui, &out, p.sidebar);
}

fn diff_lines_sig(lines: &[workspace::DiffLine]) -> u64 {
    let mut h = crate::util::Fnv64::seeded(lines.len() as u64);
    for l in lines {
        h.u64(text_sig(&l.text) ^ (l.kind as u64));
    }
    h.finish_u64()
}

/// Diff com calha de números e "+"/"−". Só as linhas à vista são desenhadas.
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
    let digit = plain_width(ui.painter(), "0", font.clone());
    let top = lines
        .iter()
        .filter_map(|l| l.old.max(l.new))
        .max()
        .unwrap_or(1);
    let num_w = (digit * top.to_string().len() as f32 + theme::SPACE_M).max(20.0);
    let cols = if ui.available_width() < 520.0 {
        num_w
    } else {
        num_w * 2.0
    };
    let gutter = cols + DIFF_MARK_W;
    let rev_ctx = review
        .as_ref()
        .map(|(_, sid, scope, file)| review::DiffReviewCtx {
            sid: *sid,
            scope,
            file,
            lines,
        });
    let (has_widgets, anchored_lines) = match (review.as_mut(), rev_ctx.as_ref()) {
        (Some((rev, _, _, _)), Some(ctx)) => rev.refresh_for(ctx),
        _ => (false, HashSet::new()),
    };

    let mut act: Option<(usize, HunkAct)> = None;
    let draw_row = |ui: &mut Ui,
                    i: usize,
                    width: f32,
                    text_w: f32,
                    scroll_this: bool,
                    review: &mut Option<(&mut review::ReviewState, u64, &str, &str)>,
                    act: &mut Option<(usize, HunkAct)>|
     -> f32 {
        let l = &lines[i];
        let (bg, mark, ink, mark_c) = diff_line_style(l.kind, p);
        let job = review::diff_line_job(l, lang, p, theme::MONO, ink, text_w);
        let galley = ui.painter().layout_job(job);
        let row_h = if wrap {
            (galley.size().y + 4.0).max(CODE_ROW_H)
        } else {
            CODE_ROW_H
        };
        let row_w = if wrap {
            width
        } else {
            width.max(gutter + 8.0 + galley.size().x + 12.0)
        };
        let (r, row_resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
        if scroll_this {
            ui.scroll_to_rect(r, Some(Align::Center));
        }
        if bg.a() > 0 {
            ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
        }
        {
            let painter = ui.painter();
            match l.kind {
                DiffKind::Add => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(r.min, Vec2::new(2.5, r.height())),
                        CornerRadius::ZERO,
                        p.success,
                    );
                }
                DiffKind::Del => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(r.min, Vec2::new(2.5, r.height())),
                        CornerRadius::ZERO,
                        p.danger,
                    );
                }
                DiffKind::Hunk => {
                    painter.hline(r.x_range(), r.top(), Stroke::new(1.0, p.border));
                    painter.hline(r.x_range(), r.bottom(), Stroke::new(1.0, p.border));
                }
                DiffKind::Same => {}
            }
            if bg.a() > 0 && l.kind != DiffKind::Hunk {
                painter.rect_filled(
                    egui::Rect::from_min_size(r.min, Vec2::new(gutter, r.height())),
                    CornerRadius::ZERO,
                    bg,
                );
            }
            if l.kind != DiffKind::Hunk {
                painter.vline(
                    r.left() + gutter + 1.0,
                    r.y_range(),
                    Stroke::new(1.0, p.border.gamma_multiply(0.65)),
                );
            }
            let num = |n: Option<u32>, x: f32| {
                if let Some(n) = n {
                    paint_text(
                        painter,
                        egui::pos2(x, r.top() + CODE_ROW_H / 2.0),
                        egui::Align2::RIGHT_CENTER,
                        &n.to_string(),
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
            paint_text(
                painter,
                egui::pos2(
                    r.left() + cols + DIFF_MARK_W / 2.0,
                    r.top() + CODE_ROW_H / 2.0,
                ),
                egui::Align2::CENTER_CENTER,
                mark,
                font.clone(),
                mark_c,
            );
        }
        let gy = if wrap {
            r.top() + 2.0
        } else {
            r.center().y - galley.size().y / 2.0
        };
        diff_text_painter(ui, r, l, i, staged).galley(
            egui::pos2(r.left() + gutter + 8.0, gy),
            galley,
            ink,
        );
        if l.kind == DiffKind::Hunk
            && let Some(a) = paint_hunk_actions(ui, p, r, i, staged, l.raw_hunk.is_some())
        {
            *act = Some(a);
        }
        if let (Some((rev, _, _, _)), Some(ctx)) = (review.as_mut(), rev_ctx.as_ref()) {
            rev.paint_line_overlay(ui, p, ctx, (i, r, row_resp.hovered()), width, has_widgets);
        }
        row_h
    };

    if has_widgets {
        let mut sa = if wrap {
            egui::ScrollArea::vertical().id_salt("diff-wrap")
        } else {
            egui::ScrollArea::both().id_salt("diff")
        }
        .auto_shrink([false, false]);
        if !wrap && let Some(target_idx) = scroll_to_line {
            sa = sa.vertical_scroll_offset(target_idx as f32 * CODE_ROW_H);
        }
        let out = sa.show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            let text_w = if wrap {
                (width - gutter - 16.0).max(60.0)
            } else {
                f32::INFINITY
            };
            let clip = ui.clip_rect().expand(CODE_ROW_H * 4.0);
            let h_id = Id::unique("diff-wrap-widget-heights");
            let h_key = (
                lines.len(),
                diff_lines_sig(lines),
                text_w.to_bits(),
                digit.to_bits(),
            );
            let mut cached_h = if wrap {
                ui.data(|d| d.get_temp::<((usize, u64, u32, u32), Vec<f32>)>(h_id))
                    .filter(|(k, _)| *k == h_key)
                    .map(|(_, v)| v)
                    .unwrap_or_else(|| vec![0.0; lines.len()])
            } else {
                Vec::new()
            };
            for i in 0..lines.len() {
                let row_top = ui.cursor().top();
                let known_h = if wrap {
                    cached_h.get(i).copied().unwrap_or(0.0)
                } else {
                    CODE_ROW_H
                };
                if !anchored_lines.contains(&i)
                    && scroll_to_line != Some(i)
                    && known_h > 0.0
                    && (row_top > clip.bottom() || row_top + known_h < clip.top())
                {
                    ui.allocate_exact_size(Vec2::new(width, known_h), Sense::hover());
                    continue;
                }
                let row_h = draw_row(
                    ui,
                    i,
                    width,
                    text_w,
                    scroll_to_line == Some(i),
                    &mut review,
                    &mut act,
                );
                if wrap && let Some(slot) = cached_h.get_mut(i) {
                    *slot = row_h;
                }
            }
            if wrap {
                set_temp(ui.ctx(), h_id, (h_key, cached_h));
            }
        });
        scroll_fades(ui, &out, p.sidebar);
        if !wrap {
            scroll_fades_x(ui, &out, p.sidebar);
        }
        return act;
    }

    if wrap {
        let sig = diff_lines_sig(lines);
        let sa = egui::ScrollArea::vertical()
            .id_salt("diff-wrap")
            .auto_shrink([false, false]);
        show_wrap_viewport(
            ui,
            p,
            sa,
            ids::diff_wrap_rows(lang),
            lines.len(),
            sig,
            gutter + 16.0,
            digit,
            0.0,
            scroll_to_line,
            |i| lines[i].text.len(),
            |ui, i, width, text_w| draw_row(ui, i, width, text_w, false, &mut review, &mut act),
        );
        return act;
    }

    show_code_rows(
        ui,
        p,
        "diff",
        lines.len(),
        0.0,
        scroll_to_line,
        |ui, range| {
            let width = ui.available_width();
            for i in range {
                draw_row(ui, i, width, f32::INFINITY, false, &mut review, &mut act);
            }
        },
    );
    act
}

fn show_code_rows(
    ui: &mut Ui,
    p: &Palette,
    id: &str,
    len: usize,
    item_spacing_x: f32,
    scroll_to_line: Option<usize>,
    draw_range: impl FnOnce(&mut Ui, std::ops::Range<usize>),
) {
    let mut sa = egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false]);
    if let Some(target_idx) = scroll_to_line {
        sa = sa.vertical_scroll_offset(target_idx as f32 * CODE_ROW_H);
    }
    let out = sa.show_rows(ui, CODE_ROW_H, len, |ui, range| {
        ui.spacing_mut().item_spacing = Vec2::new(item_spacing_x, 0.0);
        draw_range(ui, range);
    });
    scroll_fades(ui, &out, p.sidebar);
    scroll_fades_x(ui, &out, p.sidebar);
}

pub(in crate::app) const CODE_ROW_H: f32 = 20.0;
pub(in crate::app) const DIFF_MARK_W: f32 = 12.0;
pub(in crate::app) const WS_SPLIT_MIN: f32 = 560.0;

/// Arquivo com números de linha numa calha apagada e realce de sintaxe.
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
    let digit = plain_width(ui.painter(), "0", font.clone());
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
    let draw_row = |ui: &mut Ui,
                    line_idx: usize,
                    row_w: f32,
                    wrap_w: Option<f32>,
                    clicked: &mut Option<(usize, bool)>|
     -> egui::Rect {
        let line = &lines[line_idx];
        let tint = row_tint(line_idx);
        let bg_idx = tint.map(|_| ui.painter().add(egui::Shape::Noop));
        let draw_inner = |ui: &mut Ui| {
            if wrap_w.is_none() {
                ui.set_height(CODE_ROW_H);
            }
            let (r, g_resp) = ui.allocate_exact_size(Vec2::new(gutter, CODE_ROW_H), Sense::click());
            let is_sel = sel_range.is_some_and(|(lo, hi)| line_idx >= lo && line_idx <= hi);
            let g_hover = hover_anim(ui, &g_resp);
            if is_sel {
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(r.min, Vec2::new(2.5, r.height())),
                    CornerRadius::ZERO,
                    p.accent,
                );
            } else if g_hover > 0.02 {
                ui.painter()
                    .rect_filled(r, CornerRadius::ZERO, p.hover.gamma_multiply(g_hover));
            }
            ui.painter().vline(
                r.right(),
                r.y_range(),
                Stroke::new(1.0, p.border.gamma_multiply(0.6)),
            );
            let num_c = if is_sel {
                p.accent
            } else {
                p.text3.gamma_multiply(0.75).lerp_to_gamma(p.ink, g_hover)
            };
            paint_text(
                ui.painter(),
                egui::pos2(r.right() - 6.0, r.center().y),
                egui::Align2::RIGHT_CENTER,
                &(line_idx + 1).to_string(),
                font.clone(),
                num_c,
            );
            if hand(g_resp)
                .on_hover_text("Clique para selecionar linha (Shift para intervalo)")
                .clicked()
            {
                *clicked = Some((line_idx, shift_held));
            }
            if let Some(text_w) = wrap_w {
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
            } else if line.is_empty() || lang.is_empty() {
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
                    egui::Label::new(code_job_sized(line, lang, p, theme::MONO, p.ink)).extend(),
                );
            }
        };
        let row_rect = if wrap_w.is_some() {
            ui.horizontal_top(draw_inner).response.rect
        } else {
            ui.horizontal(draw_inner).response.rect
        };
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
        row_rect
    };

    if wrap {
        let mut h = crate::util::Fnv64::seeded(lines.len() as u64);
        for s in lines {
            h.str_fast(s);
        }
        let sig = h.finish_u64();
        let sa = egui::ScrollArea::vertical()
            .id_salt((id, "wrap"))
            .auto_shrink([false, false]);
        show_wrap_viewport(
            ui,
            p,
            sa,
            Id::unique((id, "wrap-rows")),
            lines.len(),
            sig,
            gutter + 18.0,
            digit,
            10.0,
            None,
            |i| lines[i].len(),
            |ui, i, row_w, text_w| {
                draw_row(ui, i, row_w, Some(text_w), &mut clicked)
                    .height()
                    .max(CODE_ROW_H)
            },
        );
        return clicked;
    }

    show_code_rows(ui, p, id, lines.len(), 10.0, None, |ui, range| {
        let avail_w = ui.available_width();
        for line_idx in range {
            draw_row(ui, line_idx, avail_w, None, &mut clicked);
        }
    });
    clicked
}

pub(in crate::app) fn code_job_sized(
    text: &str,
    lang: &str,
    p: &Palette,
    size: f32,
    default_ink: Color32,
) -> egui::text::LayoutJob {
    type Key = (u64, usize, u64, u32, Color32, bool);
    thread_local! {
        static CACHE: std::cell::RefCell<(
            std::collections::HashMap<Key, egui::text::LayoutJob>,
            std::collections::HashMap<Key, egui::text::LayoutJob>,
        )> = std::cell::RefCell::new((std::collections::HashMap::new(), std::collections::HashMap::new()));
    }
    let key: Key = (
        text_sig(text),
        text.len(),
        text_sig(lang),
        size.to_bits(),
        default_ink,
        p.dark,
    );
    if let Some(hit) = CACHE.with(|c| {
        let mut guard = c.borrow_mut();
        if let Some(job) = guard.0.get(&key) {
            return Some(job.clone());
        }
        guard.1.remove(&key).map(|job| {
            let out = job.clone();
            guard.0.insert(key, job);
            out
        })
    }) {
        return hit;
    }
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
    CACHE.with(|c| {
        let mut guard = c.borrow_mut();
        if guard.0.len() >= 512 {
            guard.1 = std::mem::take(&mut guard.0);
        }
        guard.0.insert(key, job.clone());
    });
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
        c if c.contains('U') => ("U", p.danger, "Em conflito"),
        _ => ("M", p.warning, "Modificado"),
    }
}

/// Caminhos absolutos dos arquivos mudados e todas as pastas acima deles, até a pasta do projeto.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_touched_rel_paths_hits_cache_and_invalidates_on_rev_or_ws_dir_change() {
        let dir = crate::util::TestDir::new("ws-touched-cache");
        let proj_dir = dir.path().join("proj");
        let wt_dir = dir.path().join("wt");
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::create_dir_all(&wt_dir).unwrap();

        let mut st = Store::default();
        let pid = st.add_project("p", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        {
            let s = st.session_mut(sid).unwrap();
            s.messages.push(Msg::Tool {
                id: "e1".into(),
                name: "Edit".into(),
                input: format!(
                    r#"{{"file_path":"{}"}}"#,
                    proj_dir.join("src/lib.rs").display()
                ),
                output: Some("ok".into()),
                is_error: false,
                started_ms: 1,
                ended_ms: 2,
            });
            s.rev = 1;
        }
        let mut app = App::new(st, None, None);
        let proj = app.store.project(pid).unwrap().clone();

        let first = app.session_touched_rel_paths(sid, &proj);
        assert!(first.contains("src/lib.rs"));
        let hit = app.session_touched_rel_paths(sid, &proj);
        assert!(
            std::rc::Rc::ptr_eq(&first, &hit),
            "unchanged (sid, rev, ws_dir, proj.path) must return cached Rc"
        );

        // Invalidation on `rev` change.
        app.store.session_mut(sid).unwrap().rev += 1;
        let after_rev = app.session_touched_rel_paths(sid, &proj);
        assert!(
            !std::rc::Rc::ptr_eq(&first, &after_rev),
            "rev change must invalidate session_touched_cache"
        );

        // Invalidation on `ws_dir` change (e.g., switching to a worktree cwd).
        {
            let s = app.store.session_mut(sid).unwrap();
            s.cwd = Some(wt_dir.clone());
            s.work = Some(crate::swarm::worktree::Work {
                kind: crate::swarm::roster::Workspace::Copy,
                root: wt_dir.clone(),
                cwd: wt_dir,
                branch: "slim/wt-cache".into(),
                base: "deadbeef".into(),
                landed: String::new(),
            });
        }
        let after_ws = app.session_touched_rel_paths(sid, &proj);
        assert!(
            !std::rc::Rc::ptr_eq(&after_rev, &after_ws),
            "ws_dir change must invalidate session_touched_cache"
        );
    }
}
