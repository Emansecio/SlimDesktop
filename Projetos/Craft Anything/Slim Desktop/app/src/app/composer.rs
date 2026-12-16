use super::*;

impl App {
    pub fn open_settings(&mut self) {
        self.mcp_ui.on_open(self.selected_project_id());
        self.dlg.dialog = Some(Dialog::Settings);
    }

    /// Checagens automáticas (foto e autoteste) nunca leem o login de verdade nem falam com provedores.
    pub fn use_demo_accounts(&mut self) {
        self.accounts = crate::accounts::Accounts::demo("");
    }

    pub fn set_backdrop_fixed_time(&mut self, t: Option<f32>) {
        self.backdrop.set_fixed_time(t);
    }

    pub fn destroy_gl(&mut self, gl: &eframe::glow::Context) {
        self.backdrop.destroy(gl);
    }

    pub fn demo_settings(&mut self, tab: &str) {
        self.dlg.settings_tab = match tab {
            "backdrop" => SettingsTab::Backdrop,
            "shortcuts" => SettingsTab::Shortcuts,
            "providers" => SettingsTab::Providers,
            "mcp" => SettingsTab::Mcp,
            "projects" => SettingsTab::Projects,
            "about" => SettingsTab::About,
            _ => SettingsTab::General,
        };
        if tab == "subagents" {
            self.store.settings.subagent_custom_enabled = true;
            self.store.settings.subagent_provider = "anthropic".into();
            self.store.settings.subagent_model = "claude-sonnet-4-6".into();
            self.dlg.settings_jump_section = Some(4);
        }
        self.open_settings();
    }

    pub fn open_new_project(&mut self) {
        self.dlg.dialog = Some(Dialog::NewProject {
            name: String::new(),
            path: String::new(),
            agent: AgentKind::Slim,
            autonomy: self.store.settings.default_autonomy,
            error: String::new(),
        });
    }

    // ---------- conversa ----------

    pub(in crate::app) fn chat_column(&mut self, ui: &mut Ui) {
        let sid = self
            .store
            .selected_session
            .filter(|s| self.store.session(*s).is_some());
        let p = self.theme.palette;
        let bd_state = match sid {
            Some(id) if self.asks.contains_key(&id) || self.paused.contains_key(&id) => {
                AgentBackdropState::Waiting
            }
            Some(id) if self.busy(id) => AgentBackdropState::Working,
            _ => AgentBackdropState::Idle,
        };
        self.backdrop.set_agent_state(bd_state);
        self.backdrop.paint(
            ui,
            &p,
            &self.store.settings.backdrop,
            sid.is_some(),
            self.store.settings.reduce_motion,
            self.theme.dark_t,
        );
        let Some(sid) = sid else {
            self.new_session_screen(ui);
            return;
        };
        self.header(ui, Some(sid));
        self.find_bar(ui);
        if self.subagent_detail_view(ui, sid) {
            return;
        }
        let h_id = Id::unique(("composer-height", sid));
        let composer_h = ui.data(|d| d.get_temp::<f32>(h_id)).unwrap_or(104.0);
        let transcript_h = (ui.available_height() - composer_h).max(80.0);
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending);
        let side = ((full - col) / 2.0).max(16.0);
        let t = self.view_t(ui.ctx());
        let reduce = self.store.settings.reduce_motion;
        let jump_id = ids::jump_to_end(sid);
        let mut jump = ui
            .data_mut(|d| d.remove_temp::<bool>(jump_id))
            .unwrap_or(false);
        let minimap_id = Id::unique(("minimap-scroll", sid));
        let minimap_scroll = ui.data_mut(|d| d.remove_temp::<f32>(minimap_id));
        let smooth_id = Id::unique(("smooth-scroll", sid));
        let wheel_y = ui.input(|i| {
            let raw_y: f32 = i
                .raw
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum();
            if raw_y != 0.0 {
                raw_y
            } else {
                i.smooth_scroll_delta.y
            }
        });
        if wheel_y != 0.0 || reduce || minimap_scroll.is_some() {
            ui.data_mut(|d| d.remove_temp::<(f32, f32, f64, f32, bool)>(smooth_id));
        }
        let smooth_offset = if wheel_y != 0.0 || reduce || minimap_scroll.is_some() {
            None
        } else {
            ui.data(|d| d.get_temp::<(f32, f32, f64, f32, bool)>(smooth_id))
                .map(|(from_y, to_y, since, dur, pin_end)| {
                    let x = if dur <= 0.0 {
                        1.0
                    } else {
                        (((ui.input(|i| i.time) - since) as f32) / dur).clamp(0.0, 1.0)
                    };
                    if x >= 1.0 {
                        ui.data_mut(|d| d.remove_temp::<(f32, f32, f64, f32, bool)>(smooth_id));
                        jump |= pin_end;
                        to_y
                    } else {
                        ui.ctx().request_repaint();
                        from_y + (to_y - from_y) * egui::emath::easing::cubic_out(x)
                    }
                })
        };
        let mut pinned = self.ui_state(sid).is_none_or(|u| u.chat_pinned);
        if jump {
            pinned = true;
        } else if wheel_y > 0.0 {
            pinned = false;
        }
        let live = self.busy(sid) || self.tcache.stream_md.as_ref().is_some_and(|s| s.sid == sid);
        let finding = self.tcache.find.as_ref().is_some_and(|f| f.scroll);
        let follow = pinned && live && !reduce && wheel_y <= 0.0 && smooth_offset.is_none();
        let initial_stick = pinned && !(live && !reduce) && smooth_offset.is_none();
        let follow_target_id = Id::unique(("follow-target", sid));
        let follow_anim_id = Id::unique(("follow-y", sid));
        let prev_off = self
            .ui_state(sid)
            .and_then(|u| u.chat_scroll_prev)
            .map_or(0.0, |(o, _)| o);
        let follow_offset = if follow && !finding && !jump {
            ui.data(|d| d.get_temp::<f32>(follow_target_id))
                .filter(|&target| target > prev_off + 0.5)
                .map(|target| {
                    let eased = ease_to(ui.ctx(), follow_anim_id, target, theme::MOTION_MOVE);
                    if (target - eased).abs() < 0.5 {
                        target
                    } else {
                        ui.ctx().request_repaint();
                        eased.max(prev_off)
                    }
                })
        } else {
            None
        };
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            let rise = if reduce {
                0.0
            } else {
                (1.0 - t) * PAGE_RISE_PX
            };
            ui.add_space(rise);
            let mut sa = egui::ScrollArea::vertical()
                .id_salt(("transcript", sid))
                .max_height(transcript_h - rise)
                .auto_shrink([false, false])
                .stick_to_bottom(initial_stick && minimap_scroll.is_none());
            if let Some(y) = minimap_scroll.or(smooth_offset).or(follow_offset) {
                sa = sa.vertical_scroll_offset(y);
            }
            let out = sa.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        ui.add_space(theme::SPACE_L);
                        self.swarm_agent_banner(ui, sid);
                        self.transcript(ui, sid);
                        self.swarm_footer(ui, sid);
                        ui.add_space(theme::SPACE_M);
                        self.recover_card(ui, sid);
                        self.stall_notice(ui, sid);
                        ui.add_space(theme::SPACE_XL);
                    });
                });
                if jump {
                    let (end, _) = ui.allocate_exact_size(Vec2::splat(1.0), Sense::hover());
                    ui.scroll_to_rect(end, Some(Align::BOTTOM));
                }
                if let Some(f) = &mut self.tcache.find {
                    f.scroll = false;
                }
            });
            let end_target = (out.content_size.y - out.inner_rect.height()).max(0.0);
            if follow && !finding && !jump {
                set_temp(ui.ctx(), follow_target_id, end_target);
                if (end_target - out.state.clamped_offset().y).abs() >= 0.5 {
                    ui.ctx().request_repaint();
                }
            } else {
                ui.data_mut(|d| {
                    d.remove_temp::<f32>(follow_target_id);
                    d.remove_temp::<f32>(follow_anim_id);
                });
            }
            if self
                .backdrop
                .is_rich_on(&self.store.settings.backdrop, true)
            {
                if out.state.clamped_offset().y > 2.0 {
                    ui.painter().hline(
                        out.inner_rect.x_range(),
                        out.inner_rect.top(),
                        Stroke::new(1.0, p.border),
                    );
                }
            } else {
                scroll_fades_h(ui, &out, p.page, BIG_FADE);
            }
            let (cur_off, cur_h) = (out.state.clamped_offset().y, out.content_size.y);
            let hidden = (cur_h - cur_off - out.inner_rect.height()).max(0.0);
            let ui_st = self.ui_state_mut(sid);
            let prev = ui_st.chat_scroll_prev.replace((cur_off, cur_h));
            let next_pin = update_chat_pin(pinned, prev, cur_off, cur_h, hidden, wheel_y, jump);
            ui_st.chat_pinned = next_pin;
            if let (Some(layout), Some(sess)) =
                (self.tcache.turn_layout.get(&sid), self.store.session(sid))
            {
                let hits: &[usize] = if self.tcache.find.is_some() {
                    self.tcache
                        .find_hits
                        .as_ref()
                        .filter(|(id, rev, len, _, _)| {
                            *id == sid && *rev == sess.rev && *len == sess.messages.len()
                        })
                        .map_or(&[], |(_, _, _, _, h)| h.as_ref())
                } else {
                    &[]
                };
                let est: Vec<f32> = layout
                    .segs
                    .iter()
                    .map(|seg| seg.height(col).unwrap_or(seg.last.1.max(48.0)))
                    .collect();
                let est_total = est.iter().sum::<f32>().max(1.0);
                let (mut entries, mut y_acc) = (Vec::with_capacity(layout.segs.len()), 0.0f32);
                for (ti, (seg, sh)) in layout.segs.iter().zip(est.iter()).enumerate() {
                    if seg.from_user {
                        let (start, end) =
                            (seg.start as usize, seg.start as usize + seg.len as usize);
                        let preview = layout
                            .meta
                            .get(ti)
                            .map(|m| m.minimap_preview.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| match sess.messages.get(start) {
                                Some(Msg::User { text, .. }) => {
                                    minimap::first_line_preview(text, 90)
                                }
                                _ => String::new(),
                            });
                        let pos = hits.partition_point(|&h| h < start);
                        entries.push(minimap::MinimapEntry {
                            y_frac: (y_acc / est_total).clamp(0.0, 1.0),
                            edited: seg.edited,
                            has_error: seg.has_error,
                            is_find_hit: hits.get(pos).is_some_and(|&h| h < end),
                            preview,
                            at_ms: seg.user_at,
                        });
                    }
                    y_acc += *sh;
                }
                if let Some((target_y, is_click)) = minimap::paint_minimap(
                    ui,
                    &p,
                    Id::unique(("minimap", sid)),
                    out.inner_rect,
                    cur_off,
                    cur_h,
                    &entries,
                    store::local_offset_s(),
                    store::now_ms(),
                ) {
                    if is_click && !reduce {
                        push_smooth_scroll(
                            ui.ctx(),
                            smooth_id,
                            cur_off,
                            target_y,
                            theme::MOTION_MOVE,
                            false,
                        );
                    } else {
                        set_temp(ui.ctx(), minimap_id, target_y);
                    }
                    self.ui_state_mut(sid).chat_pinned = false;
                    ui.ctx().request_repaint();
                }
            }
            let seen_id = Id::unique(("mensagens-vistas", sid));
            let count =
                self.store
                    .session(sid)
                    .map_or(0, |s| match self.tcache.turn_layout.get(&sid) {
                        Some(l) if l.rev == s.rev && l.len == s.messages.len() => l.talk,
                        _ => s
                            .messages
                            .iter()
                            .filter(|m| matches!(m, Msg::User { .. } | Msg::Assistant { .. }))
                            .count(),
                    });
            if hidden < 40.0 {
                set_temp(ui.ctx(), seen_id, count);
            }
            let seen = ui.data(|d| d.get_temp::<usize>(seen_id)).unwrap_or(count);
            let show = ease_to(
                ui.ctx(),
                seen_id.with("botao-t"),
                if hidden > 160.0 { 1.0 } else { 0.0 },
                theme::MOTION_MOVE,
            );
            if show > 0.01 {
                let unread_n = count.saturating_sub(seen);
                let label = match unread_n {
                    0 => "Ir para o fim".to_string(),
                    1 => "1 mensagem nova".to_string(),
                    n => format!("{n} mensagens novas"),
                };
                let live_dot = self.busy(sid) || unread_n > 0;
                let dot_extra = if live_dot { 12.0 } else { 0.0 };
                let galley = measure_text(ui.painter(), &label, theme::medium(theme::FS_SMALL));
                let pill_w = ease_to(
                    ui.ctx(),
                    seen_id.with("botao-w"),
                    galley.size().x + 44.0 + dot_extra,
                    theme::MOTION_FAST,
                );
                let size = Vec2::new(pill_w, 32.0);
                let pill_rise = if reduce { 0.0 } else { (1.0 - show) * 10.0 };
                let center = egui::pos2(
                    out.inner_rect.center().x,
                    out.inner_rect.bottom() - 14.0 - size.y / 2.0 + pill_rise,
                );
                let base_r = egui::Rect::from_center_size(center, size);
                let r = egui::Rect::from_center_size(
                    center,
                    size * if reduce { 1.0 } else { 0.95 + 0.05 * show },
                );
                let resp = ui.interact(base_r, seen_id.with("ir"), Sense::click());
                ax_btn(&resp, &label);
                let h = hover_anim(ui, &resp);
                let draw_r = pressed(ui, &resp, r);
                let radius = CornerRadius::same((draw_r.height() / 2.0) as u8);
                let mut shadow = theme::shadow_float(&p).as_shape(draw_r, radius);
                shadow.fill = shadow.fill.gamma_multiply(show);
                ui.painter().add(shadow);
                let pill_border = if live_dot {
                    p.border.lerp_to_gamma(p.info, 0.35 + 0.25 * h)
                } else {
                    p.border.lerp_to_gamma(p.border_strong, h)
                };
                rect_box(
                    ui.painter(),
                    draw_r,
                    radius.nw,
                    theme::raised_fill(&p)
                        .lerp_to_gamma(p.highlight, h * 0.5)
                        .gamma_multiply(show),
                    Stroke::new(1.0, pill_border.gamma_multiply(show)),
                );
                if p.dark {
                    let inset = f32::from(radius.nw);
                    ui.painter().line_segment(
                        [
                            egui::pos2(draw_r.left() + inset, draw_r.top() + 1.0),
                            egui::pos2(draw_r.right() - inset, draw_r.top() + 1.0),
                        ],
                        Stroke::new(1.0, Color32::from_white_alpha(0x1a).gamma_multiply(show)),
                    );
                }
                let mut text_x = draw_r.left() + 14.0;
                if live_dot {
                    let pulse = if reduce {
                        1.0
                    } else {
                        ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
                        0.65 + 0.35 * ((ui.input(|i| i.time) as f32 * 3.2).sin() * 0.5 + 0.5)
                    };
                    let dot_c = egui::pos2(draw_r.left() + 14.0, draw_r.center().y);
                    ui.painter().circle_filled(
                        dot_c,
                        5.2,
                        p.info.gamma_multiply(0.22 * pulse * show),
                    );
                    ui.painter()
                        .circle_filled(dot_c, 3.0, p.info.gamma_multiply(pulse * show));
                    text_x += 12.0;
                }
                galley_mid_y(
                    ui.painter(),
                    text_x,
                    draw_r.center().y,
                    galley,
                    p.ink.gamma_multiply(show),
                );
                paint_chevron(
                    ui.painter(),
                    egui::pos2(draw_r.right() - 16.0, draw_r.center().y),
                    1.0,
                    p.text2.lerp_to_gamma(p.ink, h).gamma_multiply(show),
                );
                focus_ring(ui, &resp, base_r, radius.nw, &p);
                if hand(resp).clicked() {
                    if reduce {
                        set_temp(ui.ctx(), jump_id, true);
                    } else {
                        let max_y = (cur_h - out.inner_rect.height()).max(0.0);
                        push_smooth_scroll(
                            ui.ctx(),
                            smooth_id,
                            cur_off,
                            max_y,
                            theme::MOTION_PAGE,
                            true,
                        );
                    }
                    ui.ctx().request_repaint();
                }
            }
        });
        let tray_outer = ui.vertical(|ui| {
            ui.add_space(theme::SPACE_M);
            ui.horizontal(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    self.composer_tray(ui, Some(sid), true);
                });
            });
            ui.add_space(theme::SPACE_S);
        });
        let h = tray_outer.response.rect.height();
        if ui
            .data(|d| d.get_temp::<f32>(h_id))
            .is_none_or(|old| (old - h).abs() > 0.25)
        {
            set_temp(ui.ctx(), h_id, h);
            ui.ctx().request_repaint();
        }
    }

    pub(in crate::app) fn header(&mut self, ui: &mut Ui, sid: Option<u64>) {
        let p = self.theme.palette;
        self.drawn.header = true;
        let scrolled = sid
            .and_then(|id| self.ui_state(id).and_then(|u| u.chat_scroll_prev))
            .is_some_and(|(off, _)| off > 8.0);
        let sep_t = ease_to(
            ui.ctx(),
            Id::unique(("hdr-sep", sid)),
            if scrolled { 1.0 } else { 0.0 },
            theme::MOTION_MOVE,
        );
        let hdr = egui::Frame::new()
            .inner_margin(margin_trbl(18, 12, SIDEBAR_PAD_TOP, 0))
            .show(ui, |ui| {
                ui.set_min_height(theme::ICON_BUTTON);
                ui.horizontal(|ui| {
                    let rail_t = 1.0 - self.sidebar_open_t;
                    if rail_t > 0.01 {
                        ui.add_space(((titlebar(ui.ctx()).1 - RAIL_W - 18.0).max(0.0)) * rail_t);
                        let (mut n_run, mut n_attn, mut n_unread) = (0usize, 0usize, 0usize);
                        for s in self
                            .store
                            .sessions
                            .iter()
                            .filter(|s| !s.archived && Some(s.id) != sid)
                        {
                            n_run += usize::from(self.busy(s.id));
                            n_attn += usize::from(
                                self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id),
                            );
                            n_unread += usize::from(s.unread);
                        }
                        let mut tip_parts = Vec::new();
                        if n_attn > 0 {
                            tip_parts.push(plural(n_attn, "pedindo você", "pedindo você"));
                        }
                        if n_run > 0 {
                            tip_parts.push(plural(n_run, "trabalhando", "trabalhando"));
                        }
                        if n_unread > 0 {
                            tip_parts.push(plural(n_unread, "não lida", "não lidas"));
                        }
                        let tip = if tip_parts.is_empty() {
                            "Mostrar a sidebar (⌘ B)".to_string()
                        } else {
                            format!("Mostrar a sidebar (⌘ B)\n{}", tip_parts.join(" · "))
                        };
                        let active_click = self.store.settings.sidebar_collapsed || rail_t > 0.5;
                        ui.scope(|ui| {
                            ui.multiply_opacity(rail_t);
                            let btn = icon_button(ui, "▯", &tip, &p);
                            if n_attn > 0 || n_run > 0 || n_unread > 0 {
                                let dot_c = if n_attn > 0 {
                                    p.warning
                                } else if n_unread > 0 {
                                    p.info
                                } else {
                                    p.text2
                                };
                                ui.painter().circle(
                                    btn.rect.right_top() + Vec2::new(-5.0, 5.0),
                                    3.0,
                                    dot_c,
                                    Stroke::new(1.5, p.page),
                                );
                            }
                            if active_click && btn.clicked() {
                                self.store.settings.sidebar_collapsed = false;
                                self.mark_dirty();
                            }
                            if let Some(pid) = self.selected_project_id()
                                && icon_button(ui, "＋", "Nova sessão (⌘ N)", &p).clicked()
                                && active_click
                            {
                                self.new_session_in(pid);
                            }
                        });
                    }
                    let Some(id) = sid else {
                        if self.selected_project_id().is_some() {
                            let rich = self
                                .backdrop
                                .is_rich_on(&self.store.settings.backdrop, false);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let open =
                                    self.store.settings.show_workspace || self.swarm_panel_shown();
                                let tip = if open {
                                    "Esconder painel (⌘⌥B)"
                                } else {
                                    "Abrir painel (⌘⌥B)"
                                };
                                let mut clicked = false;
                                if rich && !open {
                                    egui::Frame::new()
                                        .fill(p.page.gamma_multiply(0.76))
                                        .stroke(Stroke::new(1.0, p.border.gamma_multiply(0.75)))
                                        .corner_radius(CornerRadius::same(theme::RADIUS_S))
                                        .show(ui, |ui| {
                                            clicked = icon_toggle(ui, "◫", tip, &p, open).clicked();
                                        });
                                } else {
                                    clicked = icon_toggle(ui, "◫", tip, &p, open).clicked();
                                }
                                if clicked {
                                    if open {
                                        self.store.settings.show_workspace = false;
                                        self.swarm.ui.open = false;
                                    } else {
                                        self.store.settings.show_workspace = true;
                                        self.swarm.ui.open = false;
                                    }
                                    self.mark_dirty();
                                }
                            });
                        }
                        return;
                    };
                    let Some(s) = self.store.session(id) else {
                        return;
                    };
                    let title = s.title.clone();
                    if rail_t > 0.01
                        && let Some(pr) = self.store.project(s.project_id).cloned()
                    {
                        ui.scope(|ui| {
                            ui.multiply_opacity(rail_t);
                            let galley = measure_text(
                                ui.painter(),
                                &elide_chars(&pr.name, 24),
                                FontId::proportional(theme::FS_UI),
                            );
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(8.0 + PROJECT_DOT_W + galley.size().x + 8.0, 28.0),
                                Sense::click(),
                            );
                            ax_btn(&resp, &format!("Projeto: {}", pr.name));
                            let open = egui::Popup::is_id_open(
                                ui.ctx(),
                                egui::Popup::default_response_id(&resp),
                            );
                            let h =
                                paint_hover_row(ui, &resp, r, theme::ROW_RADIUS, &p, open, false);
                            ui.painter().circle_filled(
                                egui::pos2(r.left() + 11.5, r.center().y),
                                3.5,
                                project_tone(&pr, &p),
                            );
                            galley_mid_y(
                                ui.painter(),
                                r.left() + 8.0 + PROJECT_DOT_W,
                                r.center().y,
                                galley,
                                p.text2.lerp_to_gamma(p.ink, h),
                            );
                            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                            action_popup(&resp.on_hover_text(agent::short_path(&pr.path)), |ui| {
                                self.project_menu(ui, &pr)
                            });
                            ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                            let (cr, _) =
                                ui.allocate_exact_size(Vec2::new(12.0, 28.0), Sense::hover());
                            paint_icon(ui.painter(), cr.center(), "›", 13.0, p.text3);
                            ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                        });
                    }
                    let has_lane_badge = self
                        .store
                        .session(id)
                        .is_some_and(|s| s.swarm.is_none() && s.work.is_some());
                    let buttons = 90.0;
                    let text_w =
                        (ui.available_width() - buttons - if has_lane_badge { 150.0 } else { 0.0 })
                            .max(80.0);
                    let label = ui
                        .scope(|ui| {
                            ui.set_max_width(text_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&title).font(theme::medium(theme::FS_UI)),
                                )
                                .sense(Sense::click())
                                .truncate(),
                            )
                        })
                        .inner;
                    if label
                        .on_hover_text("Dois cliques para renomear")
                        .double_clicked()
                    {
                        self.dlg.dialog = Some(Dialog::RenameSession {
                            id,
                            title,
                            focus: true,
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let panel_open =
                            self.store.settings.show_workspace || self.swarm_panel_shown();
                        let tip = if panel_open {
                            "Esconder painel (⌘⌥B)"
                        } else {
                            "Abrir painel (⌘⌥B)"
                        };
                        if icon_toggle(ui, "◫", tip, &p, panel_open).clicked() {
                            if panel_open {
                                self.store.settings.show_workspace = false;
                                self.swarm.ui.open = false;
                            } else {
                                self.store.settings.show_workspace = true;
                                self.swarm.ui.open = false;
                            }
                            self.mark_dirty();
                        }
                        let dots = icon_button(ui, "⋯", "Mais opções", &p);
                        action_popup(&dots, |ui| self.conversation_menu(ui, id));
                        if has_lane_badge {
                            ui.add_space(theme::SPACE_S);
                            self.lane_header_badge(ui, id);
                        }
                    });
                });
            });
        if sep_t > 0.01 {
            let hr = hdr.response.rect;
            let y = hr.bottom() + 4.0;
            let shade =
                Color32::from_black_alpha(if p.dark { 0x30 } else { 0x0e }).gamma_multiply(sep_t);
            let shadow_r = egui::Rect::from_min_max(
                egui::pos2(hr.left(), y),
                egui::pos2(hr.right(), y + 10.0),
            );
            paint_fade_quad(ui.painter(), shadow_r, shade, true, true);
            ui.painter().hline(
                hr.x_range(),
                y,
                Stroke::new(1.0, p.border.gamma_multiply(sep_t)),
            );
        }
    }

    /// Desenha os strips da bandeja acima do campo e devolve o topo e as coordenadas Y das
    /// divisórias (a última é a divisória entre bandeja e campo).
    fn render_dock_strips(&mut self, ui: &mut Ui, sid: u64) -> Option<(f32, Vec<f32>)> {
        const STRIPS: [fn(&mut App, &mut Ui, u64); 7] = [
            App::swarm_strip,
            App::work_strip,
            App::review_strip,
            App::context_notice,
            App::mode_transition_notice,
            App::pause_card,
            App::ask_card,
        ];
        let dock_top = ui.cursor().top();
        let inner = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut ends = Vec::new();
        for strip in STRIPS {
            let before = ui.cursor().top();
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = inner;
                strip(self, ui, sid);
            });
            if ui.cursor().top() > before {
                ends.push(ui.cursor().top());
            }
        }
        ui.spacing_mut().item_spacing = inner;
        (!ends.is_empty()).then_some((dock_top, ends))
    }

    pub(in crate::app) fn new_session_screen(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.header(ui, None);
        let t = self.view_t(ui.ctx());
        ui.multiply_opacity(t);
        let w = chat_col(ui.available_width(), self.slide_pending);
        let side = ((ui.available_width() - w) / 2.0).max(16.0);
        ui.add_space((ui.available_height() * 0.28 - 60.0).max(24.0) + (1.0 - t) * PAGE_RISE_PX);
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(w);
                if self.store.projects.is_empty() {
                    ui.horizontal(|ui| wordmark_large(ui, &p));
                    ui.add_space(theme::SPACE_L);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::click());
                    ax_btn(&resp, "Escolher a pasta do projeto");
                    let dragging = ui.input(|i| !i.raw.hovered_files.is_empty());
                    let h = anim(ui, resp.id.with("hover"), resp.hovered() || dragging);
                    let fill = if resp.is_pointer_button_down_on() {
                        p.raised.lerp_to_gamma(p.ink, 0.06)
                    } else {
                        p.raised
                    };
                    if dragging {
                        rect_fill(ui.painter(), r, theme::COMPOSER_RADIUS, fill);
                        ui.painter().extend(egui::Shape::dashed_line(
                            &rounded_rect_points(r.shrink(0.75), theme::COMPOSER_RADIUS as f32),
                            Stroke::new(1.5, p.accent),
                            5.0,
                            4.0,
                        ));
                    } else {
                        rect_box(
                            ui.painter(),
                            r,
                            theme::COMPOSER_RADIUS,
                            fill,
                            Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h)),
                        );
                    }
                    paint_glyph(
                        ui.painter(),
                        egui::Rect::from_center_size(
                            r.left_center() + Vec2::new(28.0, 0.0),
                            Vec2::splat(22.0),
                        ),
                        "📁",
                        p.text2.lerp_to_gamma(p.ink, h),
                    );
                    let (title, sub) = if dragging {
                        (
                            "Solte a pasta para criar o projeto",
                            "Só pastas viram projeto; arquivos soltos são ignorados aqui.",
                        )
                    } else {
                        (
                            "Escolher a pasta do projeto",
                            "Ou arraste uma pasta para a janela. O agente trabalha direto nela.",
                        )
                    };
                    p_txt(
                        ui.painter(),
                        r.left_center() + Vec2::new(52.0, -9.0),
                        egui::Align2::LEFT_CENTER,
                        title,
                        theme::FS_READ,
                        p.ink,
                    );
                    p_txt(
                        ui.painter(),
                        r.left_center() + Vec2::new(52.0, 10.0),
                        egui::Align2::LEFT_CENTER,
                        sub,
                        theme::FS_SMALL,
                        p.text3,
                    );
                    paint_glyph(
                        ui.painter(),
                        egui::Rect::from_center_size(
                            r.right_center() - Vec2::new(24.0, 0.0),
                            Vec2::splat(18.0),
                        ),
                        "›",
                        p.text3.lerp_to_gamma(p.ink, h),
                    );
                    focus_ring(ui, &resp, r, theme::COMPOSER_RADIUS, &p);
                    if hand(resp).clicked() {
                        self.open_new_project();
                    }
                    return;
                }
                let reduce = self.store.settings.reduce_motion;
                let view_since = self.view_since;
                let stage = |delay: f64| -> (f32, f32) {
                    if reduce {
                        return (1.0, 0.0);
                    }
                    let st = anim_progress(ui.ctx(), view_since + delay, PAGE_ANIM_S);
                    (st, (1.0 - st) * 8.0)
                };
                let ((s0, r0), (s1, r1), (s2, r2)) = (stage(0.0), stage(0.035), stage(0.070));
                ui.scope(|ui| {
                    ui.multiply_opacity(s0);
                    ui.add_space(r0);
                    ui.horizontal(|ui| wordmark_large(ui, &p));
                });
                ui.add_space(theme::SPACE_L);
                self.comp.tray_rect = None;
                ui.scope(|ui| {
                    ui.multiply_opacity(s1);
                    ui.add_space(r1);
                    self.composer_box(ui, None);
                });
                self.comp.tray_rect = self.comp.rect;
                ui.scope(|ui| {
                    ui.multiply_opacity(s2);
                    ui.add_space(r2);
                    eased_collapse(
                        ui,
                        Id::unique("new-session-starters"),
                        self.composer.trim().is_empty() && self.comp.attachments.is_empty(),
                        |ui| self.starters(ui),
                    );
                    if self.store.settings.sidebar_collapsed {
                        self.recent_sessions(ui);
                    }
                });
            });
        });
    }

    /// Embaixo do campo vazio da tela nova: pedidos comuns para começar com um clique.
    pub(in crate::app) fn starters(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        let mut items: Vec<(&str, &str, &str)> = vec![
            (
                "spark",
                "Explique este projeto",
                "Explique o que este projeto faz, como ele está organizado e por onde começar a mexer.",
            ),
            (
                ">_",
                "Rode os testes",
                "Rode os testes do projeto e corrija o que falhar.",
            ),
        ];
        if self.project_branch(pid).is_some() {
            items.push(("⇄", "Revise as mudanças", "Revise as mudanças ainda não commitadas no git: bugs, riscos e o que falta antes do commit."));
        }
        items.push(("swarm", "Monte um swarm", "/swarm "));
        ui.add_space(theme::SPACE_L);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (glyph, label, text) in items {
                let tip = if text.starts_with(SWARM_COMMAND) {
                    "Começa a mensagem com /swarm: descreva a tarefa e esta sessão vira o coordenador de uma equipe de agentes"
                } else {
                    text
                };
                if Btn::new(label, Kind::Secondary)
                    .small()
                    .icon(glyph, p.text2)
                    .show(ui, &p)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.composer = text.to_string();
                    focus_composer_at_end(ui.ctx(), text);
                }
            }
        });
    }

    /// Branch do git da pasta do projeto, relido a cada poucos segundos.
    pub(in crate::app) fn project_branch(&mut self, pid: u64) -> Option<String> {
        let dir = self.store.project(pid)?.path.clone();
        if self
            .comp
            .branch
            .as_ref()
            .is_none_or(|(d, at, _)| *d != dir || at.elapsed() > Duration::from_secs(3))
        {
            self.comp.branch = Some((dir.clone(), Instant::now(), workspace::git_branch(&dir)));
        }
        self.comp.branch.as_ref().and_then(|(_, _, b)| b.clone())
    }

    /// Embaixo do campo da tela nova: as sessões mais recentes do projeto escolhido.
    pub(in crate::app) fn recent_sessions(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        let mut latest: Vec<&store::Session> = self
            .store
            .sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| s.project_id == pid && !s.archived)
            .collect();
        if latest.is_empty() {
            return;
        }
        latest.sort_by_key(|s| std::cmp::Reverse(s.order_ms()));
        latest.truncate(3);
        let recent: Vec<_> = latest
            .into_iter()
            .map(|s| {
                (
                    s.id,
                    s.title.clone(),
                    s.updated_ms,
                    s.unread,
                    matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. })),
                )
            })
            .collect();
        let now = store::now_ms();
        ui.add_space(theme::SPACE_XXL);
        ui.horizontal(|ui| {
            ui.add_space(ROW_PAD);
            lbl_c(ui, "Continuar de onde parou", theme::FS_SMALL, p.text3);
        });
        ui.add_space(theme::SPACE_XS);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (id, title, at, unread, failed) in recent {
            let (r, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
            ax_btn(&resp, &title);
            let h = paint_hover_row(ui, &resp, r, theme::ROW_RADIUS, &p, false, false);
            let when = store::relative_time(at, now);
            let mut right = p_txt(
                ui.painter(),
                r.right_center() - Vec2::new(ROW_PAD, 0.0),
                egui::Align2::RIGHT_CENTER,
                &when,
                theme::FS_SMALL,
                p.text3,
            )
            .left();
            if self.asks.contains_key(&id) || self.paused.contains_key(&id) {
                right = ui
                    .painter()
                    .text(
                        egui::pos2(right - 10.0, r.center().y),
                        egui::Align2::RIGHT_CENTER,
                        "Esperando você",
                        theme::medium(theme::FS_SMALL),
                        p.ink,
                    )
                    .left()
                    - 4.0;
            } else if self.busy(id) {
                spinner(ui, egui::pos2(right - 12.0, r.center().y), 4.0, p.text2);
                right -= 24.0;
            } else if failed {
                paint_icon(
                    ui.painter(),
                    egui::pos2(right - 14.0, r.center().y),
                    "alert",
                    13.0,
                    p.danger,
                );
                right -= 24.0;
            } else if unread {
                ui.painter()
                    .circle_filled(egui::pos2(right - 12.0, r.center().y), 3.5, p.info);
                right -= 22.0;
            }
            paint_elided(
                ui.painter(),
                r.left_center() + Vec2::new(ROW_PAD, 0.0),
                &title,
                FontId::proportional(theme::FS_UI),
                p.text2.lerp_to_gamma(p.ink, h),
                right - r.left() - ROW_PAD - 12.0,
            );
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            if hand(resp).clicked() {
                self.select_session(id);
            }
        }
    }

    /// Seletor de projeto da tela de nova sessão.
    pub(in crate::app) fn project_switch(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        let Some(name) = self.store.project(pid).map(|x| x.name.clone()) else {
            return;
        };
        const H: f32 = theme::CONTROL_H;
        const ICON: f32 = 18.0;
        let galley = measure_text(
            ui.painter(),
            &elide_chars(&name, 24),
            FontId::proportional(theme::FS_UI),
        );
        let w = 6.0 + ICON + 7.0 + galley.size().x + 6.0 + 14.0 + 6.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, H), Sense::click());
        ax_btn(&resp, &format!("Projeto: {name}"));
        if ui.is_rect_visible(r) {
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let h = paint_hover_row(ui, &resp, r, theme::BUTTON_RADIUS, &p, open, true);
            paint_icon(
                ui.painter(),
                egui::pos2(r.left() + 6.0 + ICON / 2.0, r.center().y),
                "📁",
                14.0,
                p.text3.lerp_to_gamma(p.text2, h),
            );
            let (x, tw) = (r.left() + 6.0 + ICON + 7.0, galley.size().x);
            galley_mid_y(
                ui.painter(),
                x,
                r.center().y,
                galley,
                p.text2.lerp_to_gamma(p.ink, h),
            );
            paint_icon(
                ui.painter(),
                egui::pos2(x + tw + 13.0, r.center().y),
                "updown",
                13.0,
                p.text3.lerp_to_gamma(p.ink, h),
            );
            focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, &p);
        }
        let projects: Vec<_> = self
            .store
            .projects
            .iter()
            .map(|x| (x.id, x.name.clone(), agent::short_path(&x.path)))
            .collect();
        egui::Popup::menu(&resp.on_hover_text("Projeto desta sessão"))
            .align(egui::RectAlign::BOTTOM_START)
            .gap(10.0)
            .show(|ui| {
                ui.set_width(300.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                menu_hdr(ui, &p, "Projetos");
                let out = egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        let small_font = FontId::proportional(theme::FS_SMALL);
                        for (id, n, path) in &projects {
                            let (r, row) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 46.0),
                                Sense::click(),
                            );
                            let on = *id == pid;
                            ax_sel(&row, on, n);
                            ax_clip(ui, &row);
                            let _ =
                                paint_hover_row(ui, &row, r, theme::ROW_RADIUS, &p, false, true);
                            let max_w = r.width() - 46.0;
                            paint_elided(
                                ui.painter(),
                                egui::pos2(r.left() + 12.0, r.top() + 15.0),
                                n,
                                theme::medium(theme::FS_UI),
                                p.ink,
                                max_w,
                            );
                            let shown = fit_middle(ui.painter(), path, &small_font, max_w);
                            paint_elided(
                                ui.painter(),
                                egui::pos2(r.left() + 12.0, r.top() + 32.0),
                                &shown,
                                small_font.clone(),
                                p.text3,
                                max_w,
                            );
                            if on {
                                paint_icon(
                                    ui.painter(),
                                    egui::pos2(r.right() - 16.0, r.center().y),
                                    "✓",
                                    15.0,
                                    p.ink,
                                );
                            }
                            focus_ring(ui, &row, r, theme::ROW_RADIUS, &p);
                            if row.clicked() {
                                self.draft_project = Some(*id);
                            }
                        }
                    });
                scroll_fades(ui, &out, p.menu);
                providers::hairline(ui, &p);
                if pick_row(ui, &p, Some(("＋", p.text2)), "Novo projeto", "", false).clicked() {
                    self.open_new_project();
                }
            });
    }

    pub(in crate::app) fn composer_box(&mut self, ui: &mut Ui, sid: Option<u64>) {
        self.composer_tray(ui, sid, false);
    }

    pub(in crate::app) fn composer_tray(&mut self, ui: &mut Ui, sid: Option<u64>, with_dock: bool) {
        let p = self.theme.palette;
        self.drawn.composer = true;
        let running = sid.is_some_and(|s| self.busy(s));
        let pid = self.selected_project_id();
        let edit_id = composer_id();
        if std::mem::take(&mut self.comp.focus) {
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        let has_focus = ui.memory(|m| m.has_focus(edit_id));
        let ime_active = ime_preedit_active(ui, edit_id, has_focus);
        if has_focus && let Some(pid) = pid {
            let _ = self.project_skills(pid);
        }
        let over_menu = self.comp.cmd_menu_rect.is_some_and(|r| {
            ui.input(|i| i.pointer.hover_pos())
                .is_some_and(|at| r.contains(at))
        });
        let mut menu = match pid {
            Some(pid) if has_focus || over_menu => self.composer_menu(ui.ctx(), sid, pid),
            _ => None,
        };
        let rows = menu.as_ref().map_or(0, ComposerMenu::rows);
        let exact_slash = matches!(
            &menu,
            Some(ComposerMenu::Slash(cmds))
                if cmds.iter().any(|(c, _)| c.eq_ignore_ascii_case(self.composer.trim()))
        );
        if let Some(m) = &menu {
            let up = !ime_active
                && rows > 0
                && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowUp);
            let down = !ime_active
                && rows > 0
                && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowDown);
            let pick = !ime_active
                && rows > 0
                && (consume_exact_key(ui, egui::Modifiers::NONE, Key::Tab)
                    || (!exact_slash && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter)));
            let esc = !ime_active && consume_exact_key(ui, egui::Modifiers::NONE, Key::Escape);
            self.comp.cmd_nav.begin(up, down, false);
            if m.key() != self.comp.cmd_seen {
                self.comp.cmd_seen = m.key();
                self.comp.cmd_nav.cursor = None;
            }
            if rows > 0 {
                self.comp.cmd_nav.cursor =
                    Some(self.comp.cmd_nav.cursor.unwrap_or(0).min(rows - 1));
            }
            self.comp.cmd_nav.activate = pick && rows > 0;
            if esc {
                self.comp.cmd_hidden = Some(self.composer.clone());
            }
        }
        let allow_send_keys = rows == 0 || exact_slash;
        let mut steer_now = has_focus
            && !ime_active
            && allow_send_keys
            && running
            && consume_exact_key(ui, egui::Modifiers::ALT, Key::Enter);
        let mut send = false;
        if has_focus
            && !ime_active
            && allow_send_keys
            && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter)
        {
            if sid.is_some_and(|s| self.awaits_subagents(s)) {
                steer_now = true;
            } else {
                send = true;
            }
        }
        if has_focus
            && !ime_active
            && rows == 0
            && let Some(cur_sid) = sid
        {
            let cursor_idx = egui::text_edit::TextEditState::load(ui.ctx(), edit_id)
                .and_then(|s| s.cursor.char_range())
                .map(|r| r.primary.index.0)
                .unwrap_or_else(|| self.composer.chars().count());
            let split_b = self
                .composer
                .char_indices()
                .nth(cursor_idx)
                .map_or(self.composer.len(), |(b, _)| b);
            let on_first_line = !self.composer[..split_b].contains('\n');
            let on_last_line = !self.composer[split_b..].contains('\n');
            let want_up =
                on_first_line && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowUp);
            let want_down = self.comp.history_idx.is_some()
                && on_last_line
                && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowDown);
            if want_up || want_down {
                let prompts: Vec<String> = self
                    .store
                    .session(cur_sid)
                    .map(|s| {
                        let mut list = Vec::new();
                        for m in &s.messages {
                            if let Msg::User { text, .. } = m
                                && !text.trim().is_empty()
                                && list.last() != Some(text)
                            {
                                list.push(text.clone());
                            }
                        }
                        list
                    })
                    .unwrap_or_default();
                if want_up && !prompts.is_empty() {
                    let next = match self.comp.history_idx {
                        None => {
                            self.comp.history_stash = self.composer.clone();
                            Some(prompts.len() - 1)
                        }
                        Some(idx) => Some(idx.saturating_sub(1).min(prompts.len() - 1)),
                    };
                    if let Some(i) = next {
                        self.comp.history_idx = Some(i);
                        self.composer = prompts[i].clone();
                        focus_composer_at_end(ui.ctx(), &self.composer);
                    }
                } else if want_down && let Some(idx) = self.comp.history_idx {
                    if let Some(next) = idx.checked_add(1).filter(|&n| n < prompts.len()) {
                        let next = next.min(prompts.len() - 1);
                        self.comp.history_idx = Some(next);
                        self.composer = prompts[next].clone();
                    } else {
                        self.comp.history_idx = None;
                        self.composer = std::mem::take(&mut self.comp.history_stash);
                    }
                    focus_composer_at_end(ui.ctx(), &self.composer);
                }
            }
        }
        let composer_before = self.composer.clone();
        if std::mem::take(&mut self.cycle_mode)
            && let Some(pid) = pid
        {
            self.cycle_autonomy(sid, pid);
        }
        let in_session = sid.is_some();
        let has_handoff =
            sid.is_some_and(|s| self.ui_state(s).is_some_and(|u| u.handoff.is_some()));
        let dropping = pid.is_some() && ui.input(|i| !i.raw.hovered_files.is_empty());
        let hint = if dropping {
            "Solte para anexar à mensagem"
        } else if running {
            "Enfileirar (Enter) ou orientar (⌥ Enter)…"
        } else if has_handoff {
            "Próximo passo (ou Enter para continuar de onde parou)…"
        } else if in_session {
            "Responder ao agente…"
        } else {
            "Descreva a tarefa para o agente…"
        };
        let font = FontId::proportional(theme::FS_READ);
        let context_pair = pid.and_then(|p| self.session_context_pair(sid, p));
        let reserved_w = self.one_line_reserved_w(ui, sid, pid, context_pair);
        let text_w = (ui.available_width() - reserved_w).max(120.0);
        let swarm_tag =
            swarm::swarm_task(&self.composer).is_some() && self.swarm_offer(sid) == Some(true);
        let subagents_tag = !swarm_tag && subagents::subagents_task(&self.composer).is_some();
        let one_line_id = edit_id.with(("one-line", sid));
        let was_one_line = temp_flag(ui, one_line_id);
        let margin_needed = if was_one_line { 2.0 } else { 14.0 };
        let min_col_needed = if was_one_line { 148.0 } else { 160.0 };
        let fits = self.comp.attachments.is_empty()
            && !has_handoff
            && !swarm_tag
            && !subagents_tag
            && !self.composer.contains('\n')
            && self.composer.len() < 400
            && plain_width(ui.painter(), &self.composer, font.clone()) <= text_w - margin_needed;
        let one_line = in_session && ui.available_width() >= reserved_w + min_col_needed && fits;
        set_temp(ui.ctx(), one_line_id, one_line);
        let rich_bg = self
            .backdrop
            .is_rich_on(&self.store.settings.backdrop, in_session);
        let (composer_fill, dock_fill, idle_border) = theme::composer_surfaces(&p, rich_bg);
        let radius = theme::COMPOSER_RADIUS;
        let focus = anim(ui, edit_id.with("focus"), has_focus);
        let drop_t = anim(ui, edit_id.with("drop"), dropping);
        let stroke = idle_border
            .lerp_to_gamma(p.border_strong, focus)
            .lerp_to_gamma(p.accent, drop_t);
        let multi_t = ease_to(
            ui.ctx(),
            edit_id.with(("multi-t", sid)),
            if one_line { 0.0 } else { 1.0 },
            theme::MOTION_MOVE,
        );
        let smooth_inset = egui::lerp(2.0..=TEXT_INSET, multi_t);
        let smooth_bottom = egui::lerp(7.0..=10.0, multi_t).round() as i8;
        let margin = margin_trbl(10, 10, 7, smooth_bottom);
        let mut remove = None;
        let mut strip_mode_cmd: Option<&'static str> = None;
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
            ui.fonts_mut(|f| f.layout_job(composer_layout_job(buf.as_str(), wrap_width, &font, &p)))
        };
        let rounding = CornerRadius::same(radius);
        let mut dock_info: Option<(f32, Vec<f32>)> = None;
        let mut dock_bounds: Option<(f32, f32)> = None;
        let mut dock_bg_idx = None;
        let mut dock_sep_idx = None;
        let halo_idx = ui.painter().add(egui::Shape::Noop);
        let out = egui::Frame::new()
            .fill(composer_fill)
            .stroke(Stroke::NONE)
            .corner_radius(rounding)
            .shadow(theme::shadow_float(&p))
            .inner_margin(Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let outer_spacing = ui.spacing().item_spacing;
                if with_dock && let Some(dock_sid) = sid {
                    dock_bg_idx = Some(ui.painter().add(egui::Shape::Noop));
                    let d_top = ui.cursor().top();
                    ui.spacing_mut().item_spacing.y = 0.0;
                    eased_height(ui, Id::unique(("dock-h", sid)), |ui| {
                        ui.spacing_mut().item_spacing = outer_spacing;
                        dock_info = self.render_dock_strips(ui, dock_sid);
                    });
                    let d_bot = ui.cursor().top();
                    if d_bot > d_top + 0.5 {
                        dock_bounds = Some((d_top, d_bot));
                        dock_sep_idx = Some(ui.painter().add(egui::Shape::Noop));
                    }
                    ui.spacing_mut().item_spacing = outer_spacing;
                }
                let mut text_edit = |ui: &mut Ui, text: &mut String, rows: usize, width: f32, min_h: f32, inset: f32| {
                    ui.add(
                        TextEdit::multiline(text)
                            .id(edit_id)
                            .hint_text(RichText::new(hint).font(font.clone()).color(p.text3))
                            .frame(egui::Frame::NONE.inner_margin(Margin { left: inset.round() as i8, right: 4, top: 0, bottom: 0 }))
                            .desired_rows(rows)
                            .desired_width(width)
                            .min_size(Vec2::new(0.0, min_h))
                            .align(egui::Align2::LEFT_CENTER)
                            .font(font.clone())
                            .layouter(&mut layouter),
                    )
                };
                let attach_roots = (!self.comp.attachments.is_empty())
                    .then(|| {
                        pid.and_then(|id| self.store.project(id).cloned())
                            .map(|proj| (self.active_workspace_dir(&proj), proj.path))
                    })
                    .flatten();
                let resolved_attachments: Vec<String> = self
                    .comp
                    .attachments
                    .iter()
                    .map(|a| {
                        resolve_attachment_path(
                            a,
                            attach_roots.as_ref().map(|(w, _)| w.as_path()),
                            attach_roots.as_ref().map(|(_, p)| p.as_path()),
                        )
                    })
                    .collect();
                if !self.comp.attach_thumbs.is_empty() {
                    self.comp
                        .attach_thumbs
                        .retain(|k, _| resolved_attachments.iter().any(|r| r == k));
                }
                egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    eased_height(ui, Id::unique(("composer-anim", sid)), |ui| {
                        if one_line {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                self.attach_button(ui, pid);
                                text_edit(ui, &mut self.composer, 1, text_w, theme::CONTROL_H, smooth_inset);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    send |= self.composer_controls(ui, sid, running, pid, context_pair);
                                });
                            });
                        } else {
                            if swarm_tag
                                && composer_mode_tag(ui, &p, "swarm", "Modo swarm: esta mensagem começa uma equipe de agentes", "Esta sessão vira o coordenador de uma equipe de agentes.")
                            {
                                strip_mode_cmd = Some(SWARM_COMMAND);
                            }
                            if subagents_tag
                                && composer_mode_tag(ui, &p, "subagents", "Subagentes paralelos: esta mensagem paraleliza a tarefa com subagentes avulsos", "O agente vai paralelizar esta tarefa com até 6 subagentes avulsos nesta conversa.")
                            {
                                strip_mode_cmd = Some(SUBAGENTS_COMMAND);
                            }
                            if !resolved_attachments.is_empty() {
                                egui::Frame::NONE.inner_margin(margin_trbl(TEXT_INSET as i8, 0, 0, 10)).show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                                        for (i, resolved) in resolved_attachments.iter().enumerate() {
                                            if attachment_pill(ui, &p, resolved, &mut self.comp.attach_thumbs).clicked() {
                                                remove = Some(i);
                                            }
                                        }
                                    });
                                });
                            }
                            if let Some(cur_sid) = sid && let Some(h) = self.session_ui.get_mut(&cur_sid).and_then(|u| u.handoff.as_mut()) {
                                let (mut drop_h, mut open_origin, origin_id) = (false, false, h.from_sid);
                                egui::Frame::NONE.inner_margin(margin_trbl(TEXT_INSET as i8, 4, 0, 8)).show(ui, |ui| {
                                    card(ui, p.surface, p.border, theme::ROW_RADIUS, Margin::symmetric(10, 6), |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            lbl_c(ui, "↳", theme::FS_SMALL, p.text3);
                                            let files_lbl = if h.files.is_empty() { String::new() } else { format!(" · {}", plural(h.files.len(), "arquivo", "arquivos")) };
                                            let title = format!("Contexto de \"{}\"{files_lbl}", elide_chars(&h.from_title, 34));
                                            let lbl = ui.add(egui::Label::new(RichText::new(title).size(theme::FS_SMALL).color(p.text2)).truncate().sense(Sense::click()));
                                            if hand(lbl).on_hover_text("Voltar para a conversa de origem").clicked() { open_origin = true; }
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                if icon_button(ui, "✕", "Remover o contexto herdado", &p).clicked() { drop_h = true; }
                                                if text_link(ui, if h.expanded { "Ocultar" } else { "Ver" }, theme::FS_CAPTION, &p).clicked() { h.expanded = !h.expanded; }
                                            });
                                        });
                                        if h.expanded {
                                            ui.add_space(theme::SPACE_S);
                                            ui.painter().hline(ui.available_rect_before_wrap().x_range(), ui.cursor().top(), Stroke::new(1.0, p.border));
                                            ui.add_space(theme::SPACE_S);
                                            if !h.files.is_empty() {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                                    for (path, edited) in &h.files {
                                                        let tag = if *edited { format!("{path} (editado)") } else { path.clone() };
                                                        ui.label(RichText::new(tag).font(FontId::monospace(theme::MONO_SMALL)).color(p.text3));
                                                    }
                                                });
                                                ui.add_space(theme::SPACE_XS);
                                            }
                                            wrap_c(ui, &elide_chars(h.summary.trim(), 420), theme::FS_CAPTION, p.text3);
                                        }
                                    });
                                });
                                if drop_h {
                                    if let Some(u) = self.session_ui.get_mut(&cur_sid) {
                                        u.handoff = None;
                                    }
                                    if let Some(s) = self.store.session_mut(cur_sid) { s.continued_from = None; }
                                } else if open_origin && self.store.session(origin_id).is_some() {
                                    self.select_session(origin_id);
                                }
                            }
                            let out = egui::ScrollArea::vertical().id_salt("composer-scroll").max_height(COMPOSER_MAX_H).auto_shrink([false, true]).show(ui, |ui| {
                                text_edit(ui, &mut self.composer, if in_session { 1 } else { 2 }, f32::INFINITY, 0.0, smooth_inset);
                            });
                            if !rich_bg {
                                scroll_fades(ui, &out, composer_fill);
                            }
                            ui.add_space(theme::SPACE_M);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                self.attach_button(ui, pid);
                                if !in_session { self.project_switch(ui); }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    send |= self.composer_controls(ui, sid, running, pid, context_pair);
                                    if !in_session && let Some(pid) = pid && let Some(b) = self.project_branch(pid) {
                                        branch_tag(ui, &p, ui.available_rect_before_wrap(), &b);
                                    }
                                });
                            });
                        }
                    });
                });
            });
        let r = out.response.rect;
        if let (Some((d_top, d_bot)), Some(bg_idx), Some(sep_idx)) =
            (dock_bounds, dock_bg_idx, dock_sep_idx)
        {
            let dock_r =
                egui::Rect::from_min_max(egui::pos2(r.left(), d_top), egui::pos2(r.right(), d_bot));
            ui.painter().set(
                bg_idx,
                egui::epaint::RectShape::filled(
                    dock_r,
                    CornerRadius {
                        nw: radius,
                        ne: radius,
                        sw: 0,
                        se: 0,
                    },
                    dock_fill,
                ),
            );
            let mut ys: Vec<f32> = dock_info
                .map_or_else(Vec::new, |(_, e)| e)
                .into_iter()
                .filter(|&y| y < d_bot - 1.0)
                .collect();
            ys.push(d_bot);
            let lines = ys
                .into_iter()
                .map(|y| {
                    egui::Shape::line_segment(
                        [egui::pos2(r.left(), y), egui::pos2(r.right(), y)],
                        Stroke::new(1.0, p.border),
                    )
                })
                .collect();
            ui.painter().set(sep_idx, egui::Shape::Vec(lines));
        }
        let hovered_box = ui.rect_contains_pointer(r);
        let target_glow = if has_focus {
            1.0
        } else if hovered_box {
            0.84
        } else {
            0.0
        };
        let glow_t = ease_to(ui.ctx(), edit_id.with("rgb-glow"), target_glow, 0.42);
        if glow_t > 0.005 {
            let reduce = self.store.settings.reduce_motion;
            let phase = if reduce {
                0.14
            } else {
                ui.ctx().request_repaint();
                (self.clock0.elapsed().as_secs_f32() * 0.36).rem_euclid(1.0)
            };
            let (bloom, rim) = composer_rgb_shapes(r, radius as f32, phase, glow_t, &p);
            ui.painter().set(halo_idx, bloom);
            ui.painter().rect_stroke(
                r,
                rounding,
                Stroke::new(1.0, stroke.gamma_multiply(1.0 - glow_t * 0.45)),
                egui::StrokeKind::Inside,
            );
            ui.painter().add(rim);
        } else {
            ui.painter().rect_stroke(
                r,
                rounding,
                Stroke::new(1.0, stroke),
                egui::StrokeKind::Inside,
            );
        }
        if p.dark {
            let inset = f32::from(radius);
            ui.painter().line_segment(
                [
                    egui::pos2(r.left() + inset, r.top() + 1.0),
                    egui::pos2(r.right() - inset, r.top() + 1.0),
                ],
                Stroke::new(
                    1.0,
                    Color32::from_white_alpha(if glow_t > 0.05 { 0x1a } else { 0x10 }),
                ),
            );
        }
        if drop_t > 0.0 {
            ui.painter().extend(egui::Shape::dashed_line(
                &rounded_rect_points(r.shrink(0.5), radius as f32),
                Stroke::new(1.5, p.accent.gamma_multiply(drop_t)),
                5.0,
                4.0,
            ));
            if drop_t > 0.01 {
                let tag = "Solte para anexar";
                paint_tag(
                    ui.painter(),
                    egui::pos2(r.right() - tag_width(ui.painter(), tag) - 12.0, r.top()),
                    tag,
                    p.ink.gamma_multiply(drop_t),
                    p.menu.gamma_multiply(drop_t),
                );
            }
        }
        self.comp.rect = Some(r);
        self.comp.tray_rect = Some(r);
        if self.composer != composer_before {
            self.comp.history_idx = None;
            if let Some(pid) = pid
                && (has_focus || ui.memory(|m| m.has_focus(edit_id)))
            {
                menu = self.composer_menu(ui.ctx(), sid, pid);
                if let Some(m) = &menu
                    && m.key() != self.comp.cmd_seen
                {
                    self.comp.cmd_seen = m.key();
                    self.comp.cmd_nav.cursor = (m.rows() > 0).then_some(0);
                }
            }
        }
        if let Some(prefix) = strip_mode_cmd {
            let trimmed = self.composer.trim_start();
            let rest = trimmed
                .strip_prefix(prefix)
                .map_or(String::new(), |s| s.trim_start().to_string());
            self.composer = rest;
            focus_composer_at_end(ui.ctx(), &self.composer);
        }
        match &menu {
            Some(m) if self.comp.cmd_hidden.is_none() => {
                if let Some(pick) = self.composer_menu_ui(ui.ctx(), r, m) {
                    self.apply_menu_pick(ui.ctx(), m, pick);
                }
            }
            _ => self.comp.cmd_menu_rect = None,
        }
        if p.dark {
            let top =
                egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.top() + radius as f32));
            ui.painter().with_clip_rect(top).rect_stroke(
                r,
                rounding,
                Stroke::new(1.0, p.ink.gamma_multiply(0.06)),
                egui::StrokeKind::Inside,
            );
        }
        let halo = focus.max(drop_t);
        if halo > 0.0 {
            ui.painter().rect_stroke(
                r,
                rounding,
                Stroke::new(3.0, p.accent.gamma_multiply(0.16 * halo)),
                egui::StrokeKind::Outside,
            );
        }
        if let Some(i) = remove {
            self.comp.attachments.remove(i);
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        if !in_session && self.store.settings.sent_count < HINTS_UNTIL {
            ui.add_space(theme::SPACE_L);
            ui.horizontal(|ui| {
                ui.multiply_opacity(focus);
                for (k, w) in [
                    ("Enter", "envia"),
                    ("⇧ Enter", "nova linha"),
                    ("⇧ Tab", "troca o modo"),
                ] {
                    ui.add_space(theme::SPACE_L);
                    key_hint(ui, k, w, &p);
                    ui.add_space(theme::SPACE_S);
                }
            });
        }
        if steer_now && let Some(s) = sid {
            let text = self.message_text();
            if !text.is_empty() && self.steer(s, text) {
                self.clear_composer();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        if send {
            if running {
                if let Some(s) = sid {
                    let text = self.message_text();
                    if !text.is_empty() && !self.block_if_waiting_held(s) {
                        let sent = match self.command_while_running(s, &text) {
                            Some(done) => done,
                            None => {
                                self.queue_held.remove(&s);
                                self.enqueue(s, text);
                                true
                            }
                        };
                        if sent {
                            self.clear_composer();
                        }
                    }
                }
            } else {
                self.submit_composer();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
    }

    /// O que o menu do campo oferece agora: comandos (o texto começa com "/") ou arquivos do projeto.
    pub(in crate::app) fn composer_menu(
        &mut self,
        ctx: &egui::Context,
        sid: Option<u64>,
        pid: u64,
    ) -> Option<ComposerMenu> {
        if self.comp.cmd_hidden.as_deref() == Some(self.composer.as_str()) {
            return None;
        }
        self.comp.cmd_hidden = None;
        if let Some(q) = slash_query(&self.composer) {
            let swarm_ok = self.swarm_offer(sid) == Some(true);
            let compact_ok = sid.is_some_and(|id| self.slim_session(id).is_some());
            let q = q.to_lowercase();
            let offered = |name: &str| {
                (swarm_ok || name != SWARM_COMMAND) && (compact_ok || name != COMPACT_COMMAND)
            };
            let mut scored: Vec<(i32, String, String)> = Vec::new();
            for (name, desc) in SLASH_COMMANDS {
                if offered(name) {
                    let key = name.trim_start_matches('/');
                    if let Some(sc) = fuzzy_score(key, &q) {
                        scored.push((sc, (*name).to_string(), (*desc).to_string()));
                    }
                }
            }
            if !q.is_empty() {
                scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            }
            let mut cmds: Vec<(String, String)> =
                scored.into_iter().map(|(_, n, d)| (n, d)).collect();
            if let Some(skills) = self.project_skills(pid) {
                for (name, about) in skills.iter() {
                    if fuzzy_score(name, &q).is_some()
                        && !cmds.iter().any(|(c, _)| c[1..] == **name)
                    {
                        cmds.push((format!("/{name}"), about.clone()));
                    }
                }
            }
            return (!cmds.is_empty()).then_some(ComposerMenu::Slash(cmds));
        }
        if let Some(mode_q) = self.composer.strip_prefix("/mode ")
            && !mode_q.contains(char::is_whitespace)
        {
            const MODE_OPTIONS: &[(&str, &str)] = &[
                ("auto", "Acesso total com execução automática"),
                ("read-only", "Somente leitura no workspace"),
                ("plan", "Planejamento antes de editar"),
                ("code", "Modo de programação estruturada"),
            ];
            let q = mode_q.to_lowercase();
            let cmds: Vec<(String, String)> = MODE_OPTIONS
                .iter()
                .filter(|(opt, _)| fuzzy_score(opt, &q).is_some())
                .map(|(opt, desc)| (format!("/mode {opt}"), (*desc).to_string()))
                .collect();
            return (!cmds.is_empty()).then_some(ComposerMenu::Slash(cmds));
        }
        let cursor = egui::text_edit::TextEditState::load(ctx, composer_id())
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.primary.index.0)?;
        let (start, q) = mention_at(&self.composer, cursor)?;
        let (range, query) = (start..start + 1 + q.len(), q.to_string());
        let files = self.project_index(ctx, pid);
        let hits = files
            .as_ref()
            .map(|f| self.mention_matches_for(sid, f, &query))
            .unwrap_or_default();
        Some(ComposerMenu::Mention {
            range,
            query,
            hits,
            loading: files.is_none(),
        })
    }

    /// Skills do projeto para o menu "/" (nome, descrição).
    pub(in crate::app) fn project_skills(
        &mut self,
        pid: u64,
    ) -> Option<std::sync::Arc<Vec<(String, String)>>> {
        let dir = self.store.project(pid)?.path.clone();
        if let Some((d, skills)) = self.comp.skills_rx.poll() {
            self.comp.skills_index = Some((d, Instant::now(), std::sync::Arc::new(skills)));
        }
        let fresh = self
            .comp
            .skills_index
            .as_ref()
            .is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && !self.comp.skills_rx.is_busy() {
            let d = dir.clone();
            let _ = self
                .comp
                .skills_rx
                .spawn_wake("skills-do-projeto", move || {
                    (d.clone(), crate::slim::workspace_skills(&d))
                });
        }
        self.comp
            .skills_index
            .as_ref()
            .filter(|(d, ..)| *d == dir)
            .map(|(_, _, s)| s.clone())
    }

    /// Arquivos do projeto para o "@", lidos fora da tela e guardados por um tempo.
    pub(in crate::app) fn project_index(
        &mut self,
        ctx: &egui::Context,
        pid: u64,
    ) -> Option<std::sync::Arc<workspace::FileIndex>> {
        let dir = self.store.project(pid)?.path.clone();
        if self.fs_kind(&dir) != FsKind::Dir {
            return Some(std::sync::Arc::new(workspace::FileIndex::default()));
        }
        if let Some((d, index)) = self.comp.files_rx.poll() {
            self.comp.files_gen = self.comp.files_gen.wrapping_add(1);
            self.comp.files_index = Some((d, Instant::now(), std::sync::Arc::new(index)));
        }
        let fresh = self
            .comp
            .files_index
            .as_ref()
            .is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && !self.comp.files_rx.is_busy() {
            let d = dir.clone();
            self.comp.files_rx.spawn(ctx, move || {
                (
                    d.clone(),
                    workspace::FileIndex::new(workspace::project_files(&d, FILES_INDEX_MAX)),
                )
            });
        }
        self.comp
            .files_index
            .as_ref()
            .filter(|(d, ..)| *d == dir)
            .map(|(_, _, f)| f.clone())
    }

    pub(in crate::app) fn mention_matches_for(
        &mut self,
        sid: Option<u64>,
        index: &std::sync::Arc<workspace::FileIndex>,
        q: &str,
    ) -> Vec<String> {
        if index.files().is_empty() {
            return Vec::new();
        }
        let key = self.comp.files_gen;
        if self.comp.mention_hits.0 != key || self.comp.mention_hits.1 != q {
            self.comp.mention_hits = (key, q.to_string(), index.match_files(q, MENTION_ROWS));
        }
        let mut out = self.comp.mention_hits.2.clone();
        if let Some(s) = sid
            && let Some(layout) = self.tcache.turn_layout.get(&s)
        {
            let ql = q.to_lowercase();
            let mut boosted: Vec<String> = Vec::new();
            for meta in layout.meta.iter().rev() {
                for f in &meta.files {
                    if (ql.is_empty() || f.path.to_lowercase().contains(&ql))
                        && !boosted.contains(&f.path)
                        && index.files().iter().any(|p| p == &f.path)
                    {
                        boosted.push(f.path.clone());
                    }
                }
            }
            if !boosted.is_empty() {
                for f in out {
                    if !boosted.contains(&f) {
                        boosted.push(f);
                    }
                }
                boosted.truncate(MENTION_ROWS);
                out = boosted;
            }
        }
        out
    }

    /// O menu do campo, colado na borda de cima dele (ou na de baixo, quando não cabe em cima).
    pub(in crate::app) fn composer_menu_ui(
        &mut self,
        ctx: &egui::Context,
        anchor: egui::Rect,
        menu: &ComposerMenu,
    ) -> Option<MenuPick> {
        let p = self.theme.palette;
        const MENU_LIST_MAX_H: f32 = 280.0;
        let row_h = if matches!(menu, ComposerMenu::Slash(_)) {
            theme::ROW_H_DESC
        } else {
            theme::ROW_H
        };
        let tall = (menu.rows().max(1) as f32 * (row_h + 2.0)).min(MENU_LIST_MAX_H)
            + 30.0
            + 2.0 * theme::MENU_MARGIN as f32
            + 8.0;
        let (pos, pivot) = if anchor.top() - tall > 8.0 {
            (
                egui::pos2(anchor.left(), anchor.top() - 6.0),
                egui::Align2::LEFT_BOTTOM,
            )
        } else {
            (
                egui::pos2(anchor.left(), anchor.bottom() + 6.0),
                egui::Align2::LEFT_TOP,
            )
        };
        let w = anchor.width().min(460.0) - 2.0 * theme::MENU_MARGIN as f32;
        let mut pick = None;
        let menu_fade = self.popup_layer_fade_id(ctx, ids::composer_menu());
        let nav = &mut self.comp.cmd_nav;
        let area = egui::Area::new(ids::composer_menu())
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .pivot(pivot)
            .show(ctx, |ui| {
                ui.multiply_opacity(menu_fade);
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let scroll = egui::ScrollArea::vertical()
                        .id_salt("menu-do-campo-scroll")
                        .max_height(MENU_LIST_MAX_H)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            match menu {
                                ComposerMenu::Slash(cmds) => {
                                    for (name, desc) in cmds {
                                        let row = MenuRow {
                                            lead: Some(("◇", p.accent)),
                                            title: name,
                                            desc,
                                            ..MenuRow::default()
                                        };
                                        if nav_row(ui, &p, nav, row).0 {
                                            pick = Some(MenuPick::Command(name.clone()));
                                        }
                                    }
                                }
                                ComposerMenu::Mention {
                                    query,
                                    hits,
                                    loading,
                                    ..
                                } => {
                                    if hits.is_empty() {
                                        let text = if *loading {
                                            "Lendo os arquivos do projeto…".to_string()
                                        } else {
                                            format!(
                                                "Nenhum arquivo com “{}”.",
                                                elide_chars(query, 32)
                                            )
                                        };
                                        menu_note(ui, &p, &text, theme::ROW_H);
                                    }
                                    for f in hits {
                                        let (dir, name) =
                                            f.rsplit_once('/').unwrap_or(("", f.as_str()));
                                        let dir = elide_middle(dir, 36);
                                        let row = MenuRow {
                                            lead: Some(("📄", p.text3)),
                                            title: name,
                                            trailing: &dir,
                                            ..MenuRow::default()
                                        };
                                        let (hit, resp) = nav_row(ui, &p, nav, row);
                                        resp.on_hover_text(f);
                                        if hit {
                                            pick = Some(MenuPick::File(f.clone()));
                                        }
                                    }
                                }
                            }
                        });
                    scroll_fades(ui, &scroll, p.menu);
                    ui.add_space(theme::SPACE_XS);
                    key_hints_footer(
                        ui,
                        &p,
                        &[
                            ("↑ ↓", "navegar"),
                            ("Tab", "completar"),
                            ("Enter", "escolher"),
                            ("Esc", "fechar"),
                        ],
                    );
                });
            });
        self.comp.cmd_menu_rect = Some(area.response.rect);
        pick
    }

    /// Escolha no menu do campo: substitui o comando ou @busca e devolve o foco ao campo.
    pub(in crate::app) fn apply_menu_pick(
        &mut self,
        ctx: &egui::Context,
        menu: &ComposerMenu,
        pick: MenuPick,
    ) {
        let caret = match (menu, pick) {
            (_, MenuPick::Command(name)) => {
                self.composer = match name.as_str() {
                    "!cmd" => "! ".to_string(),
                    "!& cmd" => "!& ".to_string(),
                    other if other.starts_with("/mode ") => other.to_string(),
                    other => format!("{other} "),
                };
                self.composer.chars().count()
            }
            (ComposerMenu::Mention { range, .. }, MenuPick::File(f)) => {
                if range.end > self.composer.len()
                    || !self.composer.is_char_boundary(range.start)
                    || !self.composer.is_char_boundary(range.end)
                {
                    return;
                }
                let put = format!("@{f} ");
                self.composer.replace_range(range.clone(), &put);
                self.composer[..range.start].chars().count() + put.chars().count()
            }
            (ComposerMenu::Slash(_), MenuPick::File(_)) => return,
        };
        focus_composer_at(ctx, caret);
        self.comp.cmd_menu_rect = None;
    }

    /// Barra da busca na conversa (⌘F): campo integrado, "2 de 5", anterior/próximo e fechar.
    pub(in crate::app) fn find_bar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let open = self.tcache.find.is_some();
        let snap_id = Id::unique("find-bar-snap");
        if let Some(f) = &self.tcache.find {
            set_temp(ui.ctx(), snap_id, (f.query.clone(), f.current, f.total));
        }
        let mut close = false;
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending);
        let side = ((full - col) / 2.0).max(16.0);
        eased_collapse(ui, Id::unique("find-bar-reveal"), open, |ui| {
            let mut ghost = ui
                .data(|d| d.get_temp::<(String, usize, usize)>(snap_id))
                .unwrap_or_default();
            egui::Frame::NONE
                .inner_margin(Margin {
                    left: 0,
                    right: 12,
                    top: 0,
                    bottom: 6,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(side);
                        let id = Id::unique("busca-na-conversa");
                        let (q_str, cur_idx, tot_n) = match &self.tcache.find {
                            Some(f) => (f.query.as_str(), f.current, f.total),
                            None => (ghost.0.as_str(), ghost.1, ghost.2),
                        };
                        let status = match (q_str.trim().is_empty(), tot_n) {
                            (true, _) => String::new(),
                            (false, 0) => "Nada encontrado".to_string(),
                            (false, n) => format!("{} de {n}", cur_idx + 1),
                        };
                        let status_w = if status.is_empty() {
                            0.0
                        } else {
                            plain_width(
                                ui.painter(),
                                &status,
                                FontId::proportional(theme::FS_SMALL),
                            ) + 8.0
                        };
                        let right_w = status_w + 3.0 * (theme::ICON_BUTTON + 4.0);
                        let query_buf = match &mut self.tcache.find {
                            Some(f) => &mut f.query,
                            None => &mut ghost.0,
                        };
                        let mut step = 0i32;
                        let pill_w = (col.min(440.0) - 14.0).max(200.0);
                        let (field, step_clicks, bar_close) = search_pill(
                            ui,
                            &p,
                            id,
                            query_buf,
                            ("Buscar nesta conversa", &status),
                            (Some(pill_w), right_w, true, open),
                            |ui, p| {
                                i32::from(icon_button(ui, "⌄", "Próximo (Enter)", p).clicked())
                                    - i32::from(
                                        icon_button(ui, "⌃", "Anterior (⇧ Enter)", p).clicked(),
                                    )
                            },
                        );
                        close |= bar_close;
                        field.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::SearchInput,
                                true,
                                "Buscar nesta conversa",
                            )
                        });
                        if let Some(f) = &mut self.tcache.find {
                            if std::mem::take(&mut f.focus) {
                                field.request_focus();
                            }
                            if field.changed() {
                                f.current = 0;
                                f.scroll = true;
                            }
                            let (enter, shift, esc) = ui.input(|i| {
                                (
                                    i.key_pressed(Key::Enter),
                                    i.modifiers.shift,
                                    i.key_pressed(Key::Escape),
                                )
                            });
                            if field.lost_focus() && enter {
                                step = if shift { -1 } else { 1 };
                                field.request_focus();
                            }
                            if esc && (field.has_focus() || field.lost_focus()) {
                                close = true;
                            }
                        }
                        if step_clicks != 0 {
                            step = step_clicks;
                        }
                        if let Some(f) = &mut self.tcache.find
                            && step != 0
                            && f.total > 0
                        {
                            f.current =
                                (f.current as i32 + step).rem_euclid(f.total as i32) as usize;
                            f.scroll = true;
                        }
                    });
                });
        });
        if close {
            self.tcache.find = None;
        }
    }

    /// Contexto quase cheio: avisa acima do campo e oferece resumir aqui (`/compact`) ou continuar numa sessão nova.
    pub(in crate::app) fn context_notice(&mut self, ui: &mut Ui, sid: u64) {
        let urgent = self.asks.contains_key(&sid) || self.paused.contains_key(&sid);
        let Some(pid) = self.store.session(sid).map(|s| s.project_id) else {
            return;
        };
        let (used, window) = self.session_context_pair(Some(sid), pid).unwrap_or((0, 0));
        let share = if window > 0 {
            used as f32 / window as f32
        } else {
            0.0
        };
        let pct = (share * 100.0).round().min(100.0) as u8;
        let auto_pct = self.session_auto_compact_pct(Some(sid), pid, window);
        let warn_pct = context_warn_pct_for(auto_pct);
        // Após compactação ou rewind que reduz o uso abaixo do limiar de aviso, libera o dismiss antigo.
        if u32::from(pct) < warn_pct
            && let Some(u) = self.session_ui.get_mut(&sid)
            && u.context_notice_dismissed.is_some()
        {
            u.context_notice_dismissed = None;
        }
        let dismissed = self.ui_state(sid).and_then(|u| u.context_notice_dismissed);
        let shown = !urgent
            && window > 0
            && u32::from(pct) >= warn_pct
            && dismissed.is_none_or(|d| pct >= d.saturating_add(10) || (pct >= 95 && d < 95));
        let speculative_ready = shown
            && self
                .slim_session(sid)
                .and_then(|(aid, cwd)| crate::slim::context_telemetry_snapshot(&cwd, &aid))
                .is_some_and(|t| t.speculative_ready);
        let can_compact = self.slim_session(sid).is_some() && !self.waiting_held.contains_key(&sid);
        let running = self.runs.contains_key(&sid);
        let p = self.theme.palette;
        let (mut fresh, mut compact_now, mut dismiss_now) = (false, false, false);
        if dock_notice_visible(ui, Id::unique(("contexto", sid)), shown) {
            announce(
                ui,
                Id::unique(("aviso-contexto", sid)),
                "A conversa está perto do limite de contexto do modelo.",
            );
        }
        dock_notice_frame(
            ui,
            Id::unique(("contexto", sid)),
            shown,
            "alert",
            15.0,
            p.warning,
            p.warning,
            |ui| {
                let fresh_btn = Btn::new("Continuar em sessão nova", Kind::Secondary).small();
                let compact_btn = Btn::new("Resumir", Kind::Soft)
                    .small()
                    .enabled(!self.compacting.contains(&sid));
                let bw = fresh_btn.width(ui)
                    + if can_compact {
                        compact_btn.width(ui) + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    }
                    + 28.0;
                let msg = if speculative_ready && auto_pct > 0 {
                    format!(
                        "A conversa já usa {pct}% do contexto · resumo automático pré-calculado (dispara em {auto_pct}%)."
                    )
                } else if auto_pct > u32::from(pct) {
                    format!(
                        "A conversa já usa {pct}% do contexto (resumo automático em {auto_pct}%)."
                    )
                } else {
                    format!(
                        "A conversa já usa {pct}% do contexto. Perto do limite, o agente esquece o começo."
                    )
                };
                let inline_w = ui.available_width() - bw - NOTICE_GAP;
                if inline_w >= 220.0 {
                    let g = prose(ui, &msg, p.text2, inline_w);
                    let (tr, tresp) =
                        ui.allocate_exact_size(Vec2::new(inline_w, g.size().y), Sense::hover());
                    ax_btn(&tresp, &msg);
                    ui.painter().galley(tr.left_top(), g, p.text2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_button(ui, "✕", "Dispensar aviso por enquanto", &p).clicked() {
                            dismiss_now = true;
                        }
                        fresh = fresh_btn
                            .show(ui, &p)
                            .on_hover_text("Abre uma sessão neste projeto com os últimos turnos desta conversa para você revisar e mandar")
                            .clicked();
                        if can_compact {
                            compact_now = compact_btn
                                .show(ui, &p)
                                .on_hover_text("Roda /compact: resume o histórico preservando esta mesma sessão e decisões antigas")
                                .clicked();
                        }
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = theme::SPACE_S;
                        let w = ui.available_width();
                        let g = prose(ui, &msg, p.text2, w);
                        let (tr, tresp) =
                            ui.allocate_exact_size(Vec2::new(w, g.size().y), Sense::hover());
                        ax_btn(&tresp, &msg);
                        ui.painter().galley(tr.left_top(), g, p.text2);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if can_compact {
                                compact_now = compact_btn
                                    .show(ui, &p)
                                    .on_hover_text("Roda /compact: resume o histórico preservando esta mesma sessão e decisões antigas")
                                    .clicked();
                            }
                            fresh = fresh_btn
                                .show(ui, &p)
                                .on_hover_text("Abre uma sessão neste projeto com os últimos turnos desta conversa para você revisar e mandar")
                                .clicked();
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, "✕", "Dispensar aviso por enquanto", &p)
                                    .clicked()
                                {
                                    dismiss_now = true;
                                }
                            });
                        });
                    });
                }
            },
        );
        if dismiss_now {
            self.ui_state_mut(sid).context_notice_dismissed = Some(pct);
        } else if fresh {
            self.continue_in_new_session(sid);
        } else if compact_now {
            if running {
                self.command_while_running(sid, COMPACT_COMMAND);
            } else if self.compact(sid, COMPACT_COMMAND.to_string(), String::new()) {
                self.queue_held.remove(&sid);
            }
        }
    }

    /// Faixa contextual ao cruzar a fronteira `Code Mode ↔ Acesso total`.
    pub(in crate::app) fn mode_transition_notice(&mut self, ui: &mut Ui, sid: u64) {
        let urgent = self.asks.contains_key(&sid)
            || self.paused.contains_key(&sid)
            || self.is_active_swarm_session(sid);
        let hint = (!urgent)
            .then(|| self.ui_state(sid).and_then(|u| u.mode_hint))
            .flatten();
        if !dock_notice_visible(ui, Id::unique(("aviso-modo", sid)), hint.is_some()) {
            return;
        }
        let Some(hint) = hint else { return };
        let p = self.theme.palette;
        let jobs = self.session_jobs(sid);
        let to_code = hint.to == Autonomy::Code;
        let (bar_c, glyph, glyph_c, msg, cta) = if to_code && jobs > 0 {
            (
                p.warning,
                "alert",
                p.warning,
                format!(
                    "Há {} em segundo plano; no Code Mode o agente não acompanha esses jobs.",
                    plural(jobs, "comando", "comandos")
                ),
                "Nova conversa em Code Mode",
            )
        } else if to_code {
            (
                p.border_strong,
                "code",
                p.text2,
                "Alternou para Code Mode · uma conversa nova mantém o cache limpo.".to_string(),
                "Nova conversa com contexto",
            )
        } else {
            (
                p.border_strong,
                "lock-open",
                p.text2,
                format!(
                    "Alternou para {} · uma conversa nova evita insistir em programas JS.",
                    hint.to.short()
                ),
                "Nova conversa com contexto",
            )
        };
        let (mut open_fresh, mut dismiss) = (false, false);
        dock_notice_frame(
            ui,
            Id::unique(("aviso-modo", sid)),
            true,
            glyph,
            14.0,
            glyph_c,
            bar_c,
            |ui| {
                let btn = Btn::new(cta, Kind::Secondary).small();
                let bw = btn.width(ui) + 28.0;
                let inline_w = ui.available_width() - bw - NOTICE_GAP;
                if inline_w >= 200.0 {
                    let g = prose(ui, &msg, p.text2, inline_w);
                    let (tr, _) =
                        ui.allocate_exact_size(Vec2::new(inline_w, g.size().y), Sense::hover());
                    ui.painter().galley(tr.left_top(), g, p.text2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_button(ui, "✕", "Continuar nesta conversa", &p).clicked() {
                            dismiss = true;
                        }
                        if btn
                            .show(ui, &p)
                            .on_hover_text("Abre uma sessão nova já neste modo com o resumo e os arquivos desta conversa anexados")
                            .clicked()
                        {
                            open_fresh = true;
                        }
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = theme::SPACE_S;
                        let w = ui.available_width();
                        let g = prose(ui, &msg, p.text2, w);
                        ui.add(egui::Label::new(g));
                        ui.horizontal(|ui| {
                            if btn
                                .show(ui, &p)
                                .on_hover_text("Abre uma sessão nova já neste modo com o resumo e os arquivos desta conversa anexados")
                                .clicked()
                            {
                                open_fresh = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, "✕", "Continuar nesta conversa", &p).clicked() {
                                    dismiss = true;
                                }
                            });
                        });
                    });
                }
            },
        );
        if dismiss && let Some(u) = self.session_ui.get_mut(&sid) {
            u.mode_hint = None;
        }
        if open_fresh {
            if let Some(u) = self.session_ui.get_mut(&sid) {
                u.mode_hint = None;
                u.pending_mode_marker = None;
            }
            if let Some(s) = self.store.session_mut(sid) {
                s.autonomy_override = Some(hint.from);
            }
            self.sync_session_engine_mode(sid);
            self.continue_in_new_session_in_mode(sid, Some(hint.to));
        }
    }

    /// Abre uma sessão nova no mesmo projeto herdando o contexto desta conversa como chip compacto.
    pub(in crate::app) fn continue_in_new_session(&mut self, sid: u64) {
        let mode = self.store.session(sid).and_then(|s| s.autonomy_override);
        self.continue_in_new_session_in_mode(sid, mode);
    }

    /// Abre uma sessão nova no mesmo projeto já no modo alvo (`target_mode`) com chip de contexto herdado.
    pub(in crate::app) fn continue_in_new_session_in_mode(
        &mut self,
        sid: u64,
        target_mode: Option<Autonomy>,
    ) {
        let Some(s) = self.store.session(sid).cloned() else {
            return;
        };
        let pid = s.project_id;
        let checkpoint = self
            .slim_session(sid)
            .and_then(|(agent_sid, cwd)| crate::slim::session_handoff_summary(&cwd, &agent_sid));
        let bundle = handoff_bundle_with_checkpoint(&s, checkpoint.as_ref());
        let origin = store::ContinuedFrom {
            session_id: sid,
            title: bundle.from_title.clone(),
            files: bundle.files.len(),
        };
        let new = self.store.add_session(pid);
        if let Some(ns) = self.store.session_mut(new) {
            ns.autonomy_override = target_mode;
            ns.continued_from = Some(origin);
        }
        self.ui_state_mut(new).handoff = Some(bundle);
        self.select_session(new);
        self.comp.focus = true;
        self.mark_dirty();
    }

    /// Lista de tarefas mais recente que o agente mandou desde a sua última mensagem.
    pub(in crate::app) fn current_plan(&mut self, sid: u64) -> Option<Vec<(String, TodoState)>> {
        let s = self.store.session(sid)?;
        let (idx, name, input) = s
            .messages
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, m)| !matches!(m, Msg::User { .. }))
            .find_map(|(i, m)| match m {
                Msg::Tool { name, input, .. } if agent::is_todo_tool(name) => {
                    Some((i, name, input))
                }
                _ => None,
            })?;
        let facts = match self.tool_facts.get(&(sid, idx)) {
            Some(f) if f.key == (name.len(), input.len()) => f.clone(),
            _ => {
                let (name, input) = (name.clone(), input.clone());
                self.facts(sid, idx, &name, &input)
            }
        };
        facts.todos.clone()
    }

    /// Plano, fila, subagentes e comandos em segundo plano numa linha só de chips.
    pub(in crate::app) fn work_strip(&mut self, ui: &mut Ui, sid: u64) {
        let urgent_prompt = self.asks.contains_key(&sid) || self.paused.contains_key(&sid);
        let held = self.queue_held.contains(&sid).then_some(TrayPart::Queue);
        let open = (!urgent_prompt)
            .then(|| self.ui_state(sid).map_or(held, |u| u.tray_open))
            .flatten();
        let plan = self.plan_part(ui, sid, open == Some(TrayPart::Plan));
        let queue = self.queue_chip(sid);
        let subs = self.subagents_part(sid, open == Some(TrayPart::Subagents));
        let jobs = self.jobs_part(sid);
        let chips = [
            plan.as_ref().map(|x| &x.0),
            queue.as_ref(),
            subs.as_ref().map(|x| &x.0),
            jobs.as_ref().map(|x| &x.0),
        ];
        let count = chips.iter().flatten().count();
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("bandeja-trabalho", sid)),
            count > 0,
            motion(ui.ctx(), MODAL_ANIM_S as f32),
        );
        if count == 0 {
            return;
        }
        let p = self.theme.palette;
        let mut pick = None;
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            dock_row(ui, |ui| {
                let (row, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), DOCK_ROW_H),
                    Sense::hover(),
                );
                let w = (row.width() - CHIP_GAP * (count - 1) as f32) / count as f32;
                for (k, chip) in chips.into_iter().flatten().enumerate() {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(row.left() + k as f32 * (w + CHIP_GAP), row.top()),
                        Vec2::new(w, row.height()),
                    );
                    if let Some(c) = tray_chip(
                        ui,
                        &p,
                        Id::unique(("chip-bandeja", sid, chip.part as u8)),
                        r,
                        chip,
                        open == Some(chip.part),
                    ) {
                        pick = Some((chip.part, c));
                    }
                }
            });
        });
        for part in [
            TrayPart::Plan,
            TrayPart::Queue,
            TrayPart::Subagents,
            TrayPart::Jobs,
        ] {
            let part_open = match part {
                TrayPart::Plan => open == Some(TrayPart::Plan) && plan.is_some(),
                TrayPart::Queue => open == Some(TrayPart::Queue) && queue.is_some(),
                TrayPart::Subagents => open == Some(TrayPart::Subagents) && subs.is_some(),
                TrayPart::Jobs => open == Some(TrayPart::Jobs) && jobs.is_some(),
            };
            let body_id = Id::unique(("dock-body", sid, part as u8));
            if !part_open && !is_collapse_active(ui.ctx(), body_id) {
                if part == TrayPart::Jobs {
                    eased_height_forget(ui.ctx(), Id::unique(("jobs-altura", sid)));
                } else if part == TrayPart::Queue {
                    eased_height_forget(ui.ctx(), Id::unique(("queue-altura", sid)));
                }
            }
            eased_collapse(ui, body_id, part_open, |ui| match part {
                TrayPart::Plan => {
                    if let Some((_, items)) = &plan {
                        let rich_bg = self
                            .backdrop
                            .is_rich_on(&self.store.settings.backdrop, true);
                        dock_body(ui, |ui| plan_body(ui, &p, sid, items, rich_bg));
                    }
                }
                TrayPart::Queue => self.queue_body(ui, sid),
                TrayPart::Subagents => {
                    if let Some((_, Some((captured_at, list)))) = &subs {
                        dock_body(ui, |ui| self.subagents_body(ui, sid, *captured_at, list));
                    }
                }
                TrayPart::Jobs => {
                    if let Some((_, jp)) = &jobs {
                        dock_body(ui, |ui| self.jobs_body(ui, sid, jp));
                    }
                }
            });
        }
        match (pick, &subs, &jobs) {
            (Some((part, ChipPick::Toggle)), ..) => {
                self.ui_state_mut(sid).tray_open = (open != Some(part)).then_some(part);
            }
            (Some((TrayPart::Subagents, ChipPick::Clear)), Some(_), _) => {
                self.dismiss_finished_subagents(sid)
            }
            (Some((TrayPart::Jobs, ChipPick::Clear)), _, Some((_, part))) => {
                self.dismiss_done_jobs(sid, part)
            }
            _ => {}
        }
    }

    /// Plano do agente enquanto ele trabalha.
    pub(in crate::app) fn plan_part(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        open: bool,
    ) -> Option<(TrayChip, Vec<(String, TodoState)>)> {
        let items = if self.runs.contains_key(&sid) {
            self.current_plan(sid)
        } else {
            None
        }
        .filter(|items| items.iter().any(|(_, st)| *st != TodoState::Done))?;
        let done = items
            .iter()
            .filter(|(_, st)| *st == TodoState::Done)
            .count();
        let now = items
            .iter()
            .find(|(_, st)| *st == TodoState::Doing)
            .or_else(|| items.iter().find(|(_, st)| *st == TodoState::Todo))
            .map_or("", |(t, _)| t.as_str());
        announce(
            ui,
            Id::unique(("aviso-plano", sid)),
            &format!("Tarefa atual: {now}"),
        );
        let chip = TrayChip {
            text: if open {
                "Plano do agente".to_owned()
            } else {
                now.to_owned()
            },
            strong: !open,
            meta: format!("{done} de {}", items.len()),
            ..TrayChip::new(
                TrayPart::Plan,
                "Plano do agente",
                "☑",
                "Mostrar o plano inteiro",
            )
        };
        Some((chip, items))
    }

    fn waiting_held_label(&self, sid: u64) -> Option<String> {
        let waiting = self.waiting_held.get(&sid)?;
        if let Some(label) = self.waiting_held_labels.get(&sid) {
            return Some(label.clone());
        }
        Some(
            self.store
                .session(sid)
                .and_then(|s| {
                    s.messages.iter().rev().find_map(|m| match m {
                        Msg::User { text, .. } if !text.trim().is_empty() => Some(text.clone()),
                        _ => None,
                    })
                })
                .unwrap_or_else(|| waiting.clone()),
        )
    }

    /// Mensagens na fila: o que vai quando o agente terminar.
    pub(in crate::app) fn queue_chip(&self, sid: u64) -> Option<TrayChip> {
        let waiting_label = self.waiting_held_label(sid);
        let items = self.queued.get(&sid);
        let count = usize::from(waiting_label.is_some()) + items.map_or(0, Vec::len);
        if count == 0 {
            return None;
        }
        let head = if let Some(label) = waiting_label.as_deref() {
            label
        } else {
            items.and_then(|v| v.first()).map(String::as_str)?
        };
        let label = match (self.queue_held.contains(&sid), count) {
            (true, _) => "Na fila · pausada".to_string(),
            (false, 1) => "Na fila".to_string(),
            (false, n) => format!("Na fila ({n})"),
        };
        let first = head.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        Some(TrayChip {
            text: format!("{label} · {first}"),
            ..TrayChip::new(
                TrayPart::Queue,
                "Fila",
                "⏱",
                "Editar, cancelar ou enviar a fila",
            )
        })
    }

    /// A fila aberta: mostra cada mensagem enfileirada com ações individuais (Orientar agora, Subir, Editar, Remover).
    pub(in crate::app) fn queue_body(&mut self, ui: &mut Ui, sid: u64) {
        let waiting_label = self.waiting_held_label(sid);
        let items = self.queued.get(&sid).cloned().unwrap_or_default();
        if waiting_label.is_none() && items.is_empty() {
            return;
        }
        let has_waiting = waiting_label.is_some();
        let total_rows = usize::from(has_waiting) + items.len();
        let head_attached = if let Some(first) = items.first()
            && !self.queue_held.contains(&sid)
            && self.runs.contains_key(&sid)
        {
            match &self.comp.head_attached {
                Some((s, t, a)) if *s == sid && t == first => *a,
                _ => {
                    let a = self.carries_attachments(sid, first);
                    self.comp.head_attached = Some((sid, first.clone(), a));
                    a
                }
            }
        } else {
            false
        };
        let p = self.theme.palette;
        let live = self.runs.contains_key(&sid);
        let held = self.queue_held.contains(&sid);
        enum QueueAct {
            CancelAllWaiting,
            Release,
            RemoveItem(usize),
            EditItem(usize),
            MoveUp(usize),
            SteerItem(usize),
        }
        let mut act: Option<QueueAct> = None;
        dock_body(ui, |ui| {
            eased_height(ui, Id::unique(("queue-altura", sid)), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if let Some(w_label) = &waiting_label {
                    let first = w_label.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                    ui.horizontal(|ui| {
                        ui.set_min_height(DOCK_ROW_H);
                        ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                        ui.add_space(DOCK_TEXT_X);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if Btn::new("Cancelar", Kind::Ghost)
                                .small()
                                .show(ui, &p)
                                .on_hover_text("Tira a fila pausada")
                                .clicked()
                            {
                                act = Some(QueueAct::CancelAllWaiting);
                            }
                            if held && Btn::new("Enviar", Kind::Ghost)
                                .small()
                                .show(ui, &p)
                                .on_hover_text(
                                    "Você parou o agente: libera a fila quando ele estiver livre",
                                )
                                .clicked()
                            {
                                act = Some(QueueAct::Release);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if total_rows > 1 {
                                    lbl_c(ui, "1.", theme::FS_CAPTION, p.text3);
                                }
                                trunc_c(ui, first, theme::FS_SMALL, p.text2).on_hover_text(w_label);
                            });
                        });
                    });
                }
                for (idx, item) in items.iter().enumerate() {
                    let first = item.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                    let row_num = usize::from(has_waiting) + idx + 1;
                    let item_attached = if idx == 0 {
                        head_attached
                    } else {
                        !held && live && self.carries_attachments(sid, item)
                    };
                    ui.horizontal(|ui| {
                    ui.set_min_height(DOCK_ROW_H);
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_space(DOCK_TEXT_X);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", "Remover da fila", &p).clicked() {
                            act = Some(QueueAct::RemoveItem(idx));
                        }
                        if icon_button(ui, "✎", "Voltar esta mensagem para o campo", &p)
                            .clicked()
                        {
                            act = Some(QueueAct::EditItem(idx));
                        }
                        if idx > 0
                            && icon_button(ui, "⌃", "Mover para o topo da fila", &p).clicked()
                        {
                            act = Some(QueueAct::MoveUp(idx));
                        }
                        if idx == 0 && !has_waiting && held
                            && Btn::new("Enviar", Kind::Ghost)
                                .small()
                                .show(ui, &p)
                                .on_hover_text("Você parou o agente: a fila espera você. Manda a fila quando ele estiver livre")
                                .clicked()
                        {
                            act = Some(QueueAct::Release);
                        } else if live && !held && !is_command(item) && !item_attached
                            && Btn::new("Enviar agora", Kind::Ghost)
                                .small()
                                .show(ui, &p)
                                .on_hover_text("Manda já para o agente, que lê na próxima pausa entre passos (⌥ Enter)")
                                .clicked()
                        {
                            act = Some(QueueAct::SteerItem(idx));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if total_rows > 1 {
                                lbl_c(
                                    ui,
                                    &format!("{row_num}."),
                                    theme::FS_CAPTION,
                                    p.text3,
                                );
                            }
                            trunc_c(ui, first, theme::FS_SMALL, p.text2).on_hover_text(item);
                        });
                    });
                });
                }
            });
        });
        let Some(act) = act else {
            return;
        };
        match act {
            QueueAct::CancelAllWaiting => {
                self.waiting_held.remove(&sid);
                self.waiting_held_labels.remove(&sid);
                self.queued.remove(&sid);
                self.queue_held.remove(&sid);
            }
            QueueAct::Release => {
                self.queue_held.remove(&sid);
            }
            QueueAct::RemoveItem(idx) => {
                let mut rest = items;
                if idx < rest.len() {
                    rest.remove(idx);
                }
                if rest.is_empty() {
                    self.queued.remove(&sid);
                    if !has_waiting {
                        self.queue_held.remove(&sid);
                    }
                } else {
                    self.queued.insert(sid, rest);
                }
            }
            QueueAct::EditItem(idx) => {
                let mut rest = items;
                if idx < rest.len() {
                    let chosen = rest.remove(idx);
                    if rest.is_empty() {
                        self.queued.remove(&sid);
                        if !has_waiting {
                            self.queue_held.remove(&sid);
                        }
                    } else {
                        self.queued.insert(sid, rest);
                    }
                    let had_draft =
                        !self.composer.trim().is_empty() && self.composer.trim() != chosen.trim();
                    let prev = std::mem::replace(&mut self.composer, chosen);
                    focus_composer_at_end(ui.ctx(), &self.composer);
                    if had_draft {
                        self.toast_with(
                            "Rascunho anterior substituído.",
                            ToastIcon::Info,
                            Some(("Desfazer", ToastAction::RestoreComposer(prev))),
                        );
                    }
                }
            }
            QueueAct::MoveUp(idx) => {
                let mut rest = items;
                if idx > 0 && idx < rest.len() {
                    let moved = rest.remove(idx);
                    rest.insert(0, moved);
                    self.queued.insert(sid, rest);
                }
            }
            QueueAct::SteerItem(idx) => {
                let mut rest = items;
                if idx < rest.len() {
                    let chosen = rest.remove(idx);
                    if rest.is_empty() {
                        self.queued.remove(&sid);
                    } else {
                        self.queued.insert(sid, rest);
                    }
                    if !self.runs.get(&sid).is_some_and(|h| h.steer(chosen.clone())) {
                        self.queue_front(sid, vec![chosen]);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    fn has_sendable_draft(&self) -> bool {
        !self.composer.trim().is_empty() || !self.comp.attachments.is_empty()
    }

    fn resolved_model_context_window(
        &self,
        provider: Option<slim_tui::api::LoginProvider>,
        model_id: &str,
    ) -> Option<u64> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return None;
        }
        provider
            .and_then(|pr| self.accounts.catalog(pr))
            .and_then(|c| c.models.iter().find(|m| m.id == model_id))
            .map(|m| m.context_tokens)
            .filter(|&w| w > 0)
            .or_else(|| model_context_window(provider, model_id))
    }

    /// Par `(usado, janela)` da alocação de contexto para exibição junto ao composer, banner,
    /// menu da conversa e aba Contexto (fonte única de verdade).
    pub(in crate::app) fn session_context_pair(
        &self,
        sid: Option<u64>,
        pid: u64,
    ) -> Option<(u64, u64)> {
        let proj = self.store.project(pid)?;
        if let Some(sid) = sid
            && let Some(s) = self.store.session(sid)
        {
            if proj.agent == AgentKind::Slim
                && let Some(cwd) = self.run_cwd(s)
            {
                let key = s
                    .agent_session
                    .as_deref()
                    .map(std::borrow::Cow::Borrowed)
                    .unwrap_or_else(|| std::borrow::Cow::Owned(format!("__local_{sid}")));
                if let Some(live) = crate::slim::context_telemetry_snapshot(&cwd, &key)
                    && live.context_window_tokens > 0
                {
                    return Some((live.estimated_tokens, live.context_window_tokens));
                }
            }
            if s.context.1 > 0 {
                return Some(s.context);
            }
        }
        if !proj.agent.is_native() {
            return None;
        }
        let provider = self.project_provider(proj);
        let model_id = self.project_model_id(proj, provider);
        let window = self.resolved_model_context_window(provider, model_id)?;
        Some((0, window))
    }

    /// Limiar efetivo de compactação automática (em %) para uma sessão/projeto, lendo `[compaction]`
    /// do `slim.toml` em cache e respeitando o teto suave da Anthropic oficial.
    pub(in crate::app) fn session_auto_compact_pct(
        &self,
        sid: Option<u64>,
        pid: u64,
        window: u64,
    ) -> u32 {
        if window == 0 {
            return 0;
        }
        let Some(proj) = self.store.project(pid) else {
            return auto_compact_pct(window);
        };
        let cwd = sid
            .and_then(|id| self.store.session(id))
            .and_then(|s| self.run_cwd(s))
            .unwrap_or_else(|| proj.path.clone());
        let policy = crate::slim::compaction_policy_for(&cwd);
        let provider = self.project_provider(proj);
        effective_auto_compact_pct(window, &policy, provider)
    }

    fn context_chip_width(&self, ui: &Ui, pair: (u64, u64)) -> f32 {
        let pct = context_pct(pair.0, pair.1);
        let text = format!("{pct}%");
        let galley = measure_text(ui.painter(), &text, FontId::proportional(theme::FS_CAPTION));
        // padding esquerdo (7) + anel (10) + espaço (5) + texto + padding direito (7)
        7.0 + 10.0 + 5.0 + galley.size().x + 7.0
    }

    fn context_chip(&mut self, ui: &mut Ui, sid: Option<u64>, pid: u64, pair: Option<(u64, u64)>) {
        let Some((used, window)) = pair else {
            return;
        };
        let p = self.theme.palette;
        let pct = context_pct(used, window);
        let share = (used as f32 / window as f32).clamp(0.0, 1.0);
        let label = format!("{pct}%");
        let w = self.context_chip_width(ui, (used, window));
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, theme::CONTROL_H), Sense::click());
        let h = ui.ctx().animate_bool(resp.id, resp.hovered());
        if h > 0.01 {
            ui.painter()
                .rect_filled(r, theme::BUTTON_RADIUS, p.border.gamma_multiply(0.75 * h));
        }
        let base_color = context_color(pct, p.text3, &p);
        let color = if pct < CONTEXT_WARN_PCT {
            base_color.lerp_to_gamma(p.ink, h * 0.7)
        } else {
            base_color
        };
        paint_ctx_ring(
            ui.painter(),
            egui::pos2(r.left() + 7.0 + 5.0, r.center().y),
            5.0,
            share,
            color,
            p.border,
        );
        p_txt(
            ui.painter(),
            egui::pos2(r.left() + 7.0 + 10.0 + 5.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            &label,
            theme::FS_CAPTION,
            color,
        );
        focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, &p);
        ax_btn(
            &resp,
            &format!(
                "Alocação de contexto: {pct}% ({} de {} tokens)",
                agent::int_br(used),
                agent::int_br(window)
            ),
        );
        let resp = hand(resp);
        let clicked = if resp.hovered() {
            let auto_pct = self.session_auto_compact_pct(sid, pid, window);
            let tip = context_chip_tooltip(used, window, pct, auto_pct);
            resp.on_hover_text(tip).clicked()
        } else {
            resp.clicked()
        };
        if clicked {
            self.open_ws_tab(Some(pid), WsTab::Context);
        }
    }

    fn one_line_reserved_w(
        &self,
        ui: &Ui,
        sid: Option<u64>,
        pid: Option<u64>,
        context_pair: Option<(u64, u64)>,
    ) -> f32 {
        let p = self.theme.palette;
        let extra_queue = f32::from(sid.is_some_and(|s| self.busy(s)) && self.has_sendable_draft())
            * (theme::CONTROL_H + 6.0);
        let mut w = 20.0
            + theme::CONTROL_H
            + 6.0
            + 6.0
            + 6.0
            + theme::CONTROL_H
            + extra_queue
            + 6.0
            + theme::SPACE_S;
        if let Some(pid) = pid
            && let Some(proj) = self.store.project(pid)
        {
            if let Some(pair) = context_pair {
                w += self.context_chip_width(ui, pair) + 6.0;
            }
            let (label, bars, _) = self.model_chip_spec(proj);
            let mut model_chip = Btn::new(&label, Kind::Ghost)
                .small()
                .height(theme::CONTROL_H)
                .chevron();
            if let Some((lit, total)) = bars {
                model_chip = model_chip.bars(lit, total);
            }
            w += model_chip.width(ui);
            if let Some(spec) = self.mode_chip_spec(sid, pid, &p) {
                w += 6.0 + 1.0 + 6.0 + spec.chip.width(ui);
            }
        }
        w
    }

    /// Lado direito da barra do campo: enviar, contexto, modelo, modo. Devolve se o enviar foi clicado.
    pub(in crate::app) fn composer_controls(
        &mut self,
        ui: &mut Ui,
        sid: Option<u64>,
        running: bool,
        pid: Option<u64>,
        context_pair: Option<(u64, u64)>,
    ) -> bool {
        let send = self.send_or_stop(ui, sid, running);
        ui.add_space(theme::SPACE_S);
        if let Some(pid) = pid {
            self.context_chip(ui, sid, pid, context_pair);
            self.model_chip(ui, pid);
            let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 14.0), Sense::hover());
            ui.painter().vline(
                sep.center().x,
                sep.y_range(),
                Stroke::new(1.0, self.theme.palette.border),
            );
            self.mode_chip(ui, sid, pid);
        }
        send
    }

    /// Botão "+" de anexar arquivos no campo de mensagem.
    pub(in crate::app) fn attach_button(&mut self, ui: &mut Ui, pid: Option<u64>) {
        let p = self.theme.palette;
        if let Some((origin_sid, for_pid, choice)) = self.dlg.attach_pick.poll()
            && let Some(files) = choice.filter(|f| !f.is_empty())
            && self.attach_paths_to_origin(origin_sid, for_pid, pid, files)
        {
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
        if control_button(
            ui,
            "＋",
            "Anexar arquivos (ou arraste para a janela)",
            pid.is_some(),
            &p,
        )
        .clicked()
            && !self.dlg.attach_pick.is_busy()
            && let Some(pid) = pid
            && let Some(dir) = self.store.project(pid).map(|pr| pr.path.clone())
        {
            let origin_sid = self.store.selected_session;
            let choice = rfd::AsyncFileDialog::new().set_directory(&dir).pick_files();
            self.dlg.attach_pick.spawn(ui.ctx(), move || {
                (
                    origin_sid,
                    pid,
                    crate::util::block_on(choice)
                        .map(|hs| hs.into_iter().map(|h| h.path().to_path_buf()).collect()),
                )
            });
        }
    }

    /// Botão redondo: enviar (seta), parar (quadrado) e enfileirar opcional quando o agente está trabalhando.
    pub(in crate::app) fn send_or_stop(
        &mut self,
        ui: &mut Ui,
        sid: Option<u64>,
        running: bool,
    ) -> bool {
        let p = self.theme.palette;
        let btn_id = Id::unique(("send-stop", sid));
        if running {
            let stopping = sid.is_some_and(|s| self.stopping.contains(&s));
            let tip = if stopping {
                "Parando o agente…"
            } else {
                "Parar o agente"
            };
            if send_stop_button(ui, btn_id, true, !stopping, false, tip, &p).clicked()
                && !stopping
                && let Some(s) = sid
            {
                self.stop(s);
            }
            if self.has_sendable_draft() {
                ui.add_space(6.0);
                let q_tip = "Enfileirar mensagem (Enter) · Orientar agora (⌥ Enter)";
                if send_stop_button(ui, btn_id.with("queue"), false, true, true, q_tip, &p)
                    .clicked()
                {
                    return true;
                }
            }
            false
        } else {
            let has_handoff =
                sid.is_some_and(|s| self.ui_state(s).is_some_and(|u| u.handoff.is_some()));
            let enabled = self.has_sendable_draft() || has_handoff;
            let tip = if has_handoff && self.composer.trim().is_empty() {
                "Enviar com o contexto herdado (Enter)"
            } else if enabled {
                "Enviar (Enter)"
            } else {
                "Escreva uma mensagem para enviar"
            };
            send_stop_button(ui, btn_id, false, enabled, false, tip, &p).clicked() && enabled
        }
    }

    /// Menu de um chip do campo de mensagem.
    fn composer_popup<'a>(&self, resp: &egui::Response) -> egui::Popup<'a> {
        let anchor = self
            .comp
            .rect
            .filter(|c| c.intersects(resp.rect))
            .map_or(resp.rect, |c| {
                egui::Rect::from_min_max(
                    egui::pos2(resp.rect.left(), c.top()),
                    egui::pos2(resp.rect.right(), c.bottom()),
                )
            });
        egui::Popup::menu(resp)
            .anchor(anchor)
            .align(egui::RectAlign::BOTTOM_END)
            .align_alternatives(&[egui::RectAlign::TOP_END])
            .gap(8.0)
    }

    fn mode_chip_spec(&self, sid: Option<u64>, pid: u64, p: &Palette) -> Option<ModeChipSpec> {
        let (kind, proj_default) = self
            .store
            .project(pid)
            .map(|pr| (pr.agent, pr.autonomy.shown_for(pr.agent)))?;
        let current = self.effective_autonomy(sid, pid);
        let offer = self.swarm_offer(sid);
        let swarm_on = offer.is_some() && swarm::swarm_task(&self.composer).is_some();
        let (label, (glyph, color), tip) = if swarm_on {
            (
                "Swarm",
                ("swarm", p.text2),
                format!(
                    "Swarm: a próxima mensagem monta uma equipe de agentes\nPermissão: {}",
                    current.short()
                ),
            )
        } else {
            let scope = if sid.is_some() {
                "Vale para esta conversa"
            } else {
                "Padrão para novas conversas neste projeto"
            };
            (
                current.short(),
                mode_icon(current, p),
                format!("{}\n{scope} · ⇧ Tab troca o modo", current.hint()),
            )
        };
        let chip_kind = if !swarm_on && current == Autonomy::Code {
            Kind::Secondary
        } else {
            Kind::Ghost
        };
        let chip = Btn::new(label, chip_kind)
            .small()
            .height(theme::CONTROL_H)
            .icon(glyph, color)
            .chevron();
        Some(ModeChipSpec {
            kind,
            proj_default,
            current,
            offer,
            swarm_on,
            chip,
            tip,
        })
    }

    /// Chip do modo: vale só para esta conversa (ou como padrão do projeto na tela de nova sessão).
    pub(in crate::app) fn mode_chip(&mut self, ui: &mut Ui, sid: Option<u64>, pid: u64) {
        let p = self.theme.palette;
        let Some(ModeChipSpec {
            kind,
            proj_default,
            current,
            offer,
            swarm_on,
            chip,
            tip,
        }) = self.mode_chip_spec(sid, pid, &p)
        else {
            return;
        };
        let resp = chip.show(ui, &p).on_hover_text(tip);
        if let Some(at) = self.comp.mode_changed_at {
            let dt = at.elapsed().as_secs_f32();
            if dt < 0.28 && !self.store.settings.reduce_motion {
                let k = (1.0 - dt / 0.28).powi(2);
                let c = if current == Autonomy::Code {
                    p.border_strong
                } else {
                    p.ink
                };
                ui.painter().rect_stroke(
                    resp.rect,
                    CornerRadius::same(theme::BUTTON_RADIUS),
                    Stroke::new(1.2, c.gamma_multiply(0.35 * k)),
                    egui::StrokeKind::Inside,
                );
                ui.ctx().request_repaint();
            } else {
                self.comp.mode_changed_at = None;
            }
        }
        let fade_id = resp.id.with("popup-fade");
        if resp.clicked() {
            set_temp(ui.ctx(), fade_id, ui.input(|i| i.time));
        }
        let reduce_motion = self.store.settings.reduce_motion;
        let (mut swarm_clicked, mut picked_mode, mut make_default) = (false, None, false);
        show_composer_menu(
            self.composer_popup(&resp),
            fade_id,
            reduce_motion,
            false,
            |ui| {
                menu_hdr(
                    ui,
                    &p,
                    if sid.is_some() {
                        "Modo desta conversa"
                    } else {
                        "Padrão de novas conversas"
                    },
                );
                ui.add_space(theme::SPACE_XXS);
                let slide_idx = ui.painter().add(egui::Shape::Noop);
                let list_top = ui.cursor().top();
                let mut slide_target: Option<(egui::Rect, Color32)> = None;
                let mut selected_target: Option<(egui::Rect, Color32)> = None;
                for &a in kind.autonomy_choices() {
                    let (_, accent) = mode_icon(a, &p);
                    let row_resp = MenuRow {
                        lead: Some(mode_icon(a, &p)),
                        title: a.short(),
                        desc: a.hint(),
                        selected: current == a,
                        hot: Some(false),
                        ..MenuRow::default()
                    }
                    .show(ui, &p);
                    if current == a {
                        selected_target = Some((row_resp.rect, accent));
                    }
                    if row_resp.hovered() {
                        slide_target = Some((row_resp.rect, accent));
                    }
                    if row_resp.clicked() {
                        picked_mode = Some(a);
                    }
                }
                if let Some((tr, accent)) = slide_target.or(selected_target) {
                    let mid = Id::unique("mode-menu-slide");
                    let rel_y = ease_to(
                        ui.ctx(),
                        mid.with("y"),
                        tr.top() - list_top,
                        theme::MOTION_MOVE,
                    );
                    let h = ease_to(ui.ctx(), mid.with("h"), tr.height(), theme::MOTION_MOVE);
                    let sr = egui::Rect::from_min_size(
                        egui::pos2(tr.left(), list_top + rel_y),
                        Vec2::new(tr.width(), h),
                    );
                    let mut shapes = theme::raised(sr, theme::ROW_RADIUS, &p);
                    let inset_y = (sr.height() * 0.24).clamp(7.0, 12.0);
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(sr.left() + 3.0, sr.top() + inset_y),
                        egui::pos2(sr.left() + 5.5, sr.bottom() - inset_y),
                    );
                    shapes.push(egui::Shape::rect_filled(
                        bar,
                        CornerRadius::same(theme::RADIUS_XXS),
                        accent.gamma_multiply(0.85),
                    ));
                    ui.painter().set(slide_idx, egui::Shape::Vec(shapes));
                }
                if sid.is_some() && current != proj_default {
                    ui.add_space(theme::SPACE_XXS);
                    menu_rule(ui, &p);
                    ui.add_space(theme::SPACE_XXS);
                    let title = format!("Definir {} como padrão", current.short());
                    let trail = format!("atual: {}", proj_default.short());
                    let row = MenuRow {
                        lead: Some(("✓", p.text3)),
                        title: &title,
                        trailing: &trail,
                        ..MenuRow::default()
                    };
                    if row
                        .show(ui, &p)
                        .on_hover_text(
                            "Aplica este modo como padrão para novas conversas neste projeto",
                        )
                        .clicked()
                    {
                        make_default = true;
                    }
                }
                if let Some(here) = offer {
                    ui.add_space(theme::SPACE_XXS);
                    menu_rule(ui, &p);
                    ui.add_space(theme::SPACE_XXS);
                    swarm_clicked = pick_row(
                        ui,
                        &p,
                        Some(("swarm", p.text2)),
                        "Swarm",
                        if here { SWARM_HERE } else { SWARM_NEW },
                        swarm_on,
                    )
                    .clicked();
                }
                ui.add_space(theme::SPACE_XXS);
                let mode_hint = if sid.is_some() {
                    "trocar modo"
                } else {
                    "trocar padrão"
                };
                key_hints_footer(ui, &p, &[("⇧ Tab", mode_hint)]);
            },
        );
        if let Some(a) = picked_mode {
            self.set_autonomy(sid, pid, a);
        }
        if make_default {
            if let Some(pr) = self.store.project_mut(pid) {
                pr.autonomy = current;
            }
            self.mark_dirty();
            self.sync_engine_modes(pid);
            self.toast(format!("Padrão do projeto: {}", current.short()));
        }
        if swarm_clicked {
            self.toggle_swarm(sid, pid);
            focus_composer_at_end(ui.ctx(), &self.composer);
        }
    }

    /// Provedor do Slim de onde vem o modelo do projeto.
    pub(in crate::app) fn project_provider(
        &self,
        proj: &store::Project,
    ) -> Option<slim_tui::api::LoginProvider> {
        crate::accounts::by_key(&proj.provider).or(self.accounts.active)
    }

    fn resolved_model_id<'a>(
        &'a self,
        prov: Option<slim_tui::api::LoginProvider>,
        raw: &'a str,
    ) -> &'a str {
        let id = raw.trim();
        if id.is_empty() && prov == self.accounts.active {
            self.accounts.default_model.as_deref().unwrap_or("")
        } else {
            id
        }
    }

    fn elided_model_name(&self, prov: Option<slim_tui::api::LoginProvider>, id: &str) -> String {
        elide_chars(
            &self
                .slim_model_name(prov, id)
                .unwrap_or_else(|| id.to_string()),
            40,
        )
    }

    /// O modelo de fato do projeto no Slim.
    pub(in crate::app) fn project_model_id<'a>(
        &'a self,
        proj: &'a store::Project,
        provider: Option<slim_tui::api::LoginProvider>,
    ) -> &'a str {
        self.resolved_model_id(provider, &proj.model)
    }

    /// O que vem depois do nome do agente no chip.
    pub(in crate::app) fn model_detail(&self, proj: &store::Project) -> String {
        if proj.agent.is_native() {
            let provider = self.project_provider(proj);
            let id = self.project_model_id(proj, provider);
            if id.is_empty() {
                return provider
                    .map(|a| crate::accounts::meta(a).name.to_string())
                    .unwrap_or_default();
            }
            return self.elided_model_name(provider, id);
        }
        elide_chars(proj.model.trim(), 40)
    }

    /// O modelo que vai responder na sessão, pelo nome legível.
    pub(in crate::app) fn turn_model(&self, sid: u64) -> String {
        let Some(s) = self.store.session(sid) else {
            return String::new();
        };
        let Some(pr) = self.store.project(s.project_id) else {
            return String::new();
        };
        match s
            .model_override
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            Some(m) => self.elided_model_name(self.project_provider(pr), m),
            None => self.model_detail(pr),
        }
    }

    /// Nome legível de um modelo de um provedor do Slim (o do catálogo), se ele estiver lá.
    pub(crate) fn slim_model_name(
        &self,
        provider: Option<slim_tui::api::LoginProvider>,
        id: &str,
    ) -> Option<String> {
        self.accounts
            .catalog(provider?)?
            .models
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.name.clone())
            .filter(|n| !n.is_empty())
    }

    /// Níveis de esforço para o modelo do projeto.
    pub(in crate::app) fn effort_levels(&self, proj: &store::Project) -> Vec<&'static str> {
        let provider = self.project_provider(proj);
        self.effort_levels_for(proj.agent, provider, self.project_model_id(proj, provider))
    }

    /// Níveis de esforço que o modelo `id` do provedor aceita.
    pub(in crate::app) fn effort_levels_for(
        &self,
        agent: AgentKind,
        provider: Option<slim_tui::api::LoginProvider>,
        id: &str,
    ) -> Vec<&'static str> {
        let all = agent.effort_levels();
        if !agent.is_native() {
            return all.to_vec();
        }
        let fallback = || {
            all.iter()
                .copied()
                .filter(|level| *level != "off")
                .collect::<Vec<_>>()
        };
        let listed = provider
            .and_then(|p| self.accounts.catalog(p))
            .and_then(|c| c.models.iter().find(|m| m.id == id))
            .map(|m| m.efforts.clone());
        let allowed = match listed {
            Some(levels) => levels,
            None => match provider.map(|p| crate::accounts::meta(p).kind) {
                Some(slim_core::provider::ProviderKind::OpenCodeGo) => {
                    match slim_core::provider::resolve_open_code_model(id) {
                        Some(m) => all
                            .iter()
                            .copied()
                            .filter(|l| m.reasoning_levels.iter().any(|r| r == l))
                            .collect(),
                        None => return fallback(),
                    }
                }
                Some(kind) => match known_effort_levels(kind, id) {
                    Some(levels) => levels.to_vec(),
                    None => return fallback(),
                },
                None => return fallback(),
            },
        };
        all.iter()
            .copied()
            .filter(|l| allowed.contains(l))
            .collect()
    }

    /// O esforço que vale quando a pessoa escolhe "Padrão" no menu.
    pub(in crate::app) fn default_effort(&self, proj: &store::Project) -> Option<&'static str> {
        let provider = self.project_provider(proj);
        self.default_effort_for(provider, self.project_model_id(proj, provider))
    }

    pub(in crate::app) fn default_effort_for(
        &self,
        provider: Option<slim_tui::api::LoginProvider>,
        id: &str,
    ) -> Option<&'static str> {
        match provider.map(|p| crate::accounts::meta(p).kind) {
            Some(slim_core::provider::ProviderKind::Anthropic) => {
                slim_core::provider::claude_default_effort(id)
            }
            _ => None,
        }
    }

    /// O esforço que vai para o Slim: o do projeto, se o modelo da execução aceita.
    pub(in crate::app) fn run_effort(&self, project: &store::Project, model: &str) -> String {
        let provider = self.project_provider(project);
        let id = self.resolved_model_id(provider, model);
        let effort = project.effort.trim();
        if self
            .effort_levels_for(project.agent, provider, id)
            .contains(&effort)
        {
            effort.to_string()
        } else {
            String::new()
        }
    }

    fn model_chip_spec(&self, proj: &store::Project) -> (String, Option<(usize, usize)>, String) {
        let detail = self.model_detail(proj);
        let levels = self.effort_levels(proj);
        let effort = levels.iter().position(|l| *l == proj.effort.trim());
        let label = if detail.is_empty() {
            "Modelo padrão".to_string()
        } else {
            detail.clone()
        };
        let model_tip = if proj.model.trim().is_empty() && !detail.is_empty() {
            format!("Modelo padrão ({detail})")
        } else {
            label.clone()
        };
        let tip = match effort {
            Some(i) => format!(
                "{model_tip}\nEsforço: {}",
                AgentKind::effort_label(levels[i])
            ),
            None => model_tip,
        };
        (label, effort.map(|i| (i + 1, levels.len())), tip)
    }

    /// Chip do modelo: painel com busca, modelos dos provedores conectados e esforço de raciocínio.
    pub(in crate::app) fn model_chip(&mut self, ui: &mut Ui, pid: u64) {
        let p = self.theme.palette;
        let Some(proj) = self.store.project(pid).cloned() else {
            return;
        };
        let (label, bars, tip) = self.model_chip_spec(&proj);
        let mut chip = Btn::new(&label, Kind::Ghost)
            .small()
            .height(theme::CONTROL_H)
            .chevron();
        if let Some((lit, total)) = bars {
            chip = chip.bars(lit, total);
        }
        let resp = chip.show(ui, &p).on_hover_text(tip);
        let fade_id = resp.id.with("popup-fade");
        let just_opened = resp.clicked();
        if just_opened {
            self.model_menu.query.clear();
            self.model_menu.query_seen.clear();
            self.model_menu.nav = ListNav::default();
            self.model_menu.more = false;
            self.model_menu.tab_anim = None;
            self.accounts.ensure_status();
            if !self.accounts.offline
                && self
                    .accounts
                    .is_connected(slim_tui::api::LoginProvider::Devin)
            {
                self.accounts
                    .refresh_models(slim_tui::api::LoginProvider::Devin);
            }
            self.model_menu.open = self.project_provider(&proj);
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| {
                d.insert_temp(fade_id, now);
                for name in ["esforco", "provedor-aba"] {
                    let id = Id::unique(name);
                    d.remove_temp::<(f32, f32, f64)>(id.with("l"));
                    d.remove_temp::<(f32, f32, f64)>(id.with("w"));
                }
            });
        }
        let reduce_motion = self.store.settings.reduce_motion;
        show_composer_menu(
            self.composer_popup(&resp),
            fade_id,
            reduce_motion,
            true,
            |ui| {
                let query_empty = self.model_menu.query.is_empty();
                let (up, down, left, right, enter, esc) = ui.input_mut(|i| {
                    (
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                        query_empty && i.consume_key(egui::Modifiers::NONE, Key::ArrowLeft),
                        query_empty && i.consume_key(egui::Modifiers::NONE, Key::ArrowRight),
                        i.consume_key(egui::Modifiers::NONE, Key::Enter),
                        i.consume_key(egui::Modifiers::NONE, Key::Escape),
                    )
                });
                if esc {
                    ui.close();
                    return;
                }
                let field = menu_search(
                    ui,
                    &p,
                    &mut self.model_menu.query,
                    "Buscar ou digitar um modelo",
                );
                if just_opened {
                    field.request_focus();
                }
                menu_rule(ui, &p);
                ui.add_space(theme::SPACE_XS);
                let typed = self.model_menu.query.trim().to_string();
                let q = typed.to_lowercase();
                if typed != self.model_menu.query_seen {
                    self.model_menu.query_seen = typed.clone();
                    self.model_menu.nav.cursor = (!q.is_empty()).then_some(0);
                }
                self.model_menu.nav.begin(up, down, enter);
                let mut pick: Option<(Option<slim_tui::api::LoginProvider>, String)> = None;
                let (mut exact, mut found) = (false, false);
                let current = proj
                    .agent
                    .is_native()
                    .then(|| (self.project_provider(&proj), proj.model.as_str()));
                if q.is_empty() {
                    self.slim_provider_tabs(ui, left, right);
                }
                let list = egui::ScrollArea::vertical()
                    .id_salt("modelos")
                    .max_height(MODEL_LIST_H)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if let Some(got) =
                            self.slim_model_list(ui, &q, current, &mut exact, &mut found)
                        {
                            pick = Some(got);
                        }
                        if !q.is_empty() && !exact {
                            if !found {
                                menu_note(
                                    ui,
                                    &p,
                                    &format!("Nenhum modelo com “{}”.", elide_chars(&typed, 32)),
                                    30.0,
                                );
                            }
                            let title = format!("Usar “{}”", elide_chars(&typed, 36));
                            let desc = if found {
                                "Usa o nome digitado"
                            } else {
                                "Enter usa esse nome mesmo assim"
                            };
                            let row = MenuRow {
                                lead: Some(("›", p.text2)),
                                title: &title,
                                desc,
                                ..MenuRow::default()
                            };
                            if nav_row(ui, &p, &mut self.model_menu.nav, row).0 {
                                pick = Some((None, typed.clone()));
                            }
                        }
                    });
                scroll_fades(ui, &list, p.menu);
                ui.add_space(theme::SPACE_XS);
                let levels = self.effort_levels(&proj);
                let default = self.default_effort(&proj);
                if !levels.is_empty() {
                    menu_rule(ui, &p);
                    ui.add_space(theme::SPACE_M);
                    let at = levels
                        .iter()
                        .position(|l| *l == proj.effort.trim())
                        .map_or(0, |i| i + 1);
                    let selected = (at > 0).then(|| levels[at - 1]);
                    let pos = |level: &str| levels.iter().position(|l| *l == level);
                    let (hint, hint_color) = match (selected, default) {
                        (Some(s), Some(d)) if pos(s) > pos(d) => (
                            format!(
                                "Acima do padrão ({}): mais lento",
                                AgentKind::effort_label(d)
                            ),
                            p.warning,
                        ),
                        (Some(s), Some(d)) if pos(s) < pos(d) => (
                            format!(
                                "Abaixo do padrão ({}): mais rápido",
                                AgentKind::effort_label(d)
                            ),
                            p.text3,
                        ),
                        (Some(s), Some(d)) if pos(s) == pos(d) => {
                            ("Padrão do modelo".to_string(), p.text3)
                        }
                        (None, Some(d)) => {
                            (format!("Padrão: {}", AgentKind::effort_label(d)), p.text3)
                        }
                        _ => ("Mais esforço, respostas mais lentas".to_string(), p.text3),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(MENU_PAD);
                        lbl_c(ui, "Esforço de raciocínio", theme::FS_SMALL, p.text2);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(MENU_PAD);
                            lbl_c(ui, &hint, theme::FS_CAPTION, hint_color);
                        });
                    });
                    ui.add_space(theme::SPACE_XS);
                    let default_label = (levels.len() < 4)
                        .then(|| {
                            default.map(|d| format!("Padrão ({})", AgentKind::effort_label(d)))
                        })
                        .flatten();
                    let mut labels = vec![default_label.as_deref().unwrap_or("Padrão")];
                    labels.extend(levels.iter().map(|l| AgentKind::effort_label(l)));
                    if let Some(i) = effort_segmented(ui, &p, Id::unique("esforco"), &labels, at) {
                        if let Some(pr) = self.store.project_mut(pid) {
                            pr.effort = if i == 0 {
                                String::new()
                            } else {
                                levels[i - 1].to_string()
                            };
                        }
                        self.mark_dirty();
                        if !cfg!(test) {
                            self.prewarm_selected();
                        }
                    }
                    ui.add_space(theme::SPACE_M);
                }
                menu_rule(ui, &p);
                menu_footer(ui, |ui| {
                    if icon_link(ui, "⚙", "Gerenciar provedores", &p).clicked() {
                        self.open_providers();
                        ui.close();
                    }
                });
                if let Some((provider, id)) = pick {
                    if let Some(pr) = provider.filter(|pr| self.accounts.active != Some(*pr)) {
                        self.accounts.use_provider(pr);
                        if self.accounts.active != Some(pr) {
                            self.toast_error(format!(
                                "Não consegui usar {}.",
                                crate::accounts::meta(pr).name
                            ));
                            return;
                        }
                    }
                    let new_provider = provider.or_else(|| self.project_provider(&proj));
                    let effective_id = self.resolved_model_id(new_provider, &id).to_string();
                    let new_levels =
                        self.effort_levels_for(AgentKind::Slim, new_provider, &effective_id);
                    let new_default = self.default_effort_for(new_provider, &effective_id);
                    let same_model = proj.model.trim() == id
                        && provider.is_none_or(|prov| {
                            proj.provider == crate::accounts::meta(prov).store_key
                        });
                    let kept_effort = if same_model {
                        proj.effort.trim().to_string()
                    } else {
                        effort_for_new_model(&proj.effort, &new_levels, new_default)
                    };
                    let effort_reset = !same_model && kept_effort != proj.effort.trim();
                    if let Some(pr) = self.store.project_mut(pid) {
                        pr.agent = AgentKind::Slim;
                        pr.model = id.clone();
                        pr.effort = kept_effort;
                        if let Some(prov) = provider {
                            pr.provider = crate::accounts::meta(prov).store_key.to_string();
                        }
                    }
                    let overflow_note =
                        self.sync_session_context_window(pid, new_provider, &effective_id);
                    let mut parts = Vec::new();
                    if effort_reset {
                        parts.push(effort_reset_note(new_default));
                    }
                    if let Some(note) = overflow_note {
                        parts.push(note);
                    }
                    if !parts.is_empty() {
                        self.toast_with(parts.join(" "), ToastIcon::Info, None);
                    }
                    self.mark_dirty();
                    if !cfg!(test) {
                        self.prewarm_selected();
                    }
                    ui.close();
                }
            },
        );
    }
}

pub(in crate::app) fn push_smooth_scroll(
    ctx: &egui::Context,
    id: Id,
    from: f32,
    to: f32,
    dur: f32,
    pin_end: bool,
) {
    set_temp(ctx, id, (from, to, ctx.input(|i| i.time), dur, pin_end));
}

pub(in crate::app) fn paint_hover_row(
    ui: &Ui,
    resp: &egui::Response,
    r: egui::Rect,
    radius: u8,
    p: &Palette,
    open: bool,
    press_fill: bool,
) -> f32 {
    let h = anim(ui, resp.id.with("hover"), resp.hovered() || open);
    let fill = if press_fill && resp.is_pointer_button_down_on() {
        p.border
    } else if h > 0.0 {
        p.hover.gamma_multiply(h)
    } else {
        return h;
    };
    rect_fill(ui.painter(), r, radius, fill);
    h
}

fn show_composer_menu(
    mut pop: egui::Popup<'_>,
    fade_id: Id,
    reduce_motion: bool,
    close_outside: bool,
    body: impl FnOnce(&mut Ui),
) {
    if close_outside {
        pop = pop.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    }
    pop.show(|ui| {
        ui.set_width(theme::MENU_WIDTH - 2.0 * theme::MENU_MARGIN as f32);
        let fade = if reduce_motion {
            1.0
        } else {
            let now = ui.input(|i| i.time);
            let since = ui.data(|d| d.get_temp::<f64>(fade_id)).unwrap_or(now);
            anim_progress(ui.ctx(), since, 0.12)
        };
        ui.multiply_opacity(fade);
        ui.spacing_mut().item_spacing.y = 2.0;
        body(ui);
    });
}

pub(in crate::app) fn lbl_c(ui: &mut Ui, text: &str, size: f32, color: Color32) -> egui::Response {
    ui.label(RichText::new(text).size(size).color(color))
}

pub(in crate::app) fn trunc_c(
    ui: &mut Ui,
    text: &str,
    size: f32,
    color: Color32,
) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).truncate())
}

pub(in crate::app) fn wrap_c(ui: &mut Ui, text: &str, size: f32, color: Color32) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap())
}

pub(in crate::app) fn p_txt(
    painter: &egui::Painter,
    pos: egui::Pos2,
    align: egui::Align2,
    text: &str,
    size: f32,
    color: Color32,
) -> egui::Rect {
    painter.text(pos, align, text, FontId::proportional(size), color)
}

pub(in crate::app) fn action_popup(resp: &egui::Response, body: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(resp).show(|ui| {
        ui.set_width(ACTION_MENU_W);
        body(ui);
    });
}

pub(in crate::app) fn menu_hdr(ui: &mut Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MENU_PAD);
        lbl_c(ui, text, theme::FS_CAPTION, p.text3);
    });
}

pub(in crate::app) fn menu_note(ui: &mut Ui, p: &Palette, text: &str, h: f32) {
    ui.horizontal(|ui| {
        ui.set_height(h);
        ui.add_space(MENU_PAD);
        lbl_c(ui, text, theme::FS_SMALL, p.text2);
    });
}

pub(in crate::app) fn key_hints_row(ui: &mut Ui, p: &Palette, hints: &[(&str, &str)], gap: f32) {
    for (n, (k, w)) in hints.iter().enumerate() {
        if n > 0 {
            ui.add_space(gap);
        }
        key_hint(ui, k, w, p);
    }
}

pub(in crate::app) fn key_hints_footer(ui: &mut Ui, p: &Palette, hints: &[(&str, &str)]) {
    menu_rule(ui, p);
    menu_footer(ui, |ui| key_hints_row(ui, p, hints, theme::SPACE_M));
}

pub(in crate::app) fn search_pill<R>(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    query: &mut String,
    (hint, status): (&str, &str),
    (width, right_w, compact, focus_on): (Option<f32>, f32, bool, bool),
    extra_buttons: impl FnOnce(&mut Ui, &Palette) -> R,
) -> (egui::Response, R, bool) {
    let focus_t = anim(
        ui,
        id.with("focus"),
        focus_on && ui.memory(|m| m.has_focus(id)),
    );
    let (mut field_resp, mut extra_out, mut close) = (None, None, false);
    let (row_h, margin_v) = if compact { (26.0, 2) } else { (28.0, 0) };
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .stroke(Stroke::new(
            1.0,
            p.border.lerp_to_gamma(p.border_strong, focus_t),
        ))
        .inner_margin(margin_trbl(
            if compact { 10 } else { ROW_PAD as i8 },
            4,
            margin_v,
            margin_v,
        ))
        .show(ui, |ui| {
            if let Some(w) = width {
                ui.set_width(w);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = if compact { 4.0 } else { theme::SPACE_S };
                let (ir, _) = ui.allocate_exact_size(Vec2::new(14.0, row_h), Sense::hover());
                let icon_c = if compact { p.text3 } else { p.text2 };
                paint_icon(
                    ui.painter(),
                    ir.center(),
                    "⌕",
                    14.0,
                    icon_c.lerp_to_gamma(p.ink, focus_t),
                );
                let mut te = TextEdit::singleline(query)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .desired_width((ui.available_width() - right_w).max(60.0))
                    .min_size(Vec2::new(0.0, row_h))
                    .hint_text(RichText::new(hint).color(p.text3))
                    .align(egui::Align2::LEFT_CENTER);
                if !compact {
                    te = te.font(FontId::proportional(theme::FS_UI));
                }
                field_resp = Some(ui.add(te));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact {
                        ui.spacing_mut().item_spacing.x = 2.0;
                    }
                    if icon_button(ui, "✕", "Fechar a busca (Esc)", p).clicked() {
                        close = true;
                    }
                    extra_out = Some(extra_buttons(ui, p));
                    if !status.is_empty() {
                        if compact {
                            ui.add_space(theme::SPACE_XS);
                        }
                        let sz = if compact {
                            theme::FS_SMALL
                        } else {
                            theme::FS_CAPTION
                        };
                        lbl_c(ui, status, sz, p.text3);
                    }
                });
            });
        });
    (field_resp.unwrap(), extra_out.unwrap(), close)
}

fn dock_notice_visible(ui: &Ui, id: Id, shown: bool) -> bool {
    ui.ctx()
        .animate_bool_with_time(id, shown, motion(ui.ctx(), MODAL_ANIM_S as f32))
        > 0.0
}

#[allow(clippy::too_many_arguments)]
fn dock_notice_frame(
    ui: &mut Ui,
    id: Id,
    shown: bool,
    glyph: &str,
    glyph_sz: f32,
    glyph_c: Color32,
    bar_c: Color32,
    body: impl FnOnce(&mut Ui),
) {
    let t = ui
        .ctx()
        .animate_bool_with_time(id, shown, motion(ui.ctx(), MODAL_ANIM_S as f32));
    if t <= 0.0 {
        return;
    }
    let dark = ui.visuals().dark_mode;
    ui.scope(|ui| {
        ui.multiply_opacity(t);
        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let r = dock_row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(DOCK_ROW_H);
                ui.spacing_mut().item_spacing.x = NOTICE_GAP;
                ui.add_space(DOCK_ICON_X - NOTICE_ICON / 2.0);
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(NOTICE_ICON), Sense::hover());
                paint_icon(ui.painter(), ir.center(), glyph, glyph_sz, glyph_c);
                body(ui);
            });
        })
        .response
        .rect;
        let tint = bar_c.gamma_multiply(if dark { 0.08 } else { 0.05 });
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(
                r.shrink2(Vec2::new(4.0, 2.0)),
                CornerRadius::same(theme::CARD_RADIUS),
                tint,
            ),
        );
    });
}

pub(in crate::app) const fn margin_trbl(left: i8, right: i8, top: i8, bottom: i8) -> Margin {
    Margin {
        left,
        right,
        top,
        bottom,
    }
}

fn composer_mode_tag(ui: &mut Ui, p: &Palette, tag: &str, a11y: &str, desc: &str) -> bool {
    let mut dismissed = false;
    egui::Frame::NONE
        .inner_margin(margin_trbl(TEXT_INSET as i8, 0, 0, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(tag_width(ui.painter(), tag), TAG_H),
                    Sense::hover(),
                );
                ax_btn(&resp, a11y);
                paint_tag(ui.painter(), r.left_center(), tag, p.text2, p.border);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "✕", "Remover comando", p).clicked() {
                        dismissed = true;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        lbl_c(ui, desc, theme::FS_SMALL, p.text2);
                    });
                });
            });
        });
    dismissed
}

struct ModeChipSpec {
    kind: AgentKind,
    proj_default: Autonomy,
    current: Autonomy,
    offer: Option<bool>,
    swarm_on: bool,
    chip: Btn<'static>,
    tip: String,
}

/// Onde uma sessão bate com a busca (ver `store::session_match`).
pub(in crate::app) type SearchMatch = Option<Option<String>>;

/// Filtros da busca da sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum SearchFilter {
    /// O agente está trabalhando (ou terminando) nela.
    Running,
    Unread,
    /// Do projeto aberto.
    Project,
}

/// Busca na conversa (⌘F).
pub(in crate::app) struct Find {
    pub(in crate::app) query: String,
    /// Qual resultado está em foco (0 = o primeiro).
    pub(in crate::app) current: usize,
    /// Quantos resultados há (contado ao desenhar a conversa).
    pub(in crate::app) total: usize,
    /// Pôr o foco no campo no próximo quadro.
    pub(in crate::app) focus: bool,
    /// Rolar até o resultado em foco no próximo quadro.
    pub(in crate::app) scroll: bool,
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    let mut needle_chars = needle_lower.chars();
    let Some(first_nc) = needle_chars.next() else {
        return true;
    };
    for (i, ch) in haystack.char_indices() {
        let mut lc = ch.to_lowercase();
        if lc.next() != Some(first_nc) {
            continue;
        }
        let mut rest_h = lc.chain(
            haystack[i + ch.len_utf8()..]
                .chars()
                .flat_map(char::to_lowercase),
        );
        if needle_chars.clone().all(|nc| rest_h.next() == Some(nc)) {
            return true;
        }
    }
    false
}

/// Mensagens (da pessoa, agente, status, raciocínio e passos) que contêm o texto buscado.
pub(in crate::app) fn find_hits(msgs: &[Msg], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    msgs.iter()
        .enumerate()
        .filter(|(_, m)| match m {
            Msg::User { text, .. }
            | Msg::Assistant { text }
            | Msg::Status { text, .. }
            | Msg::Thinking { text, .. } => contains_ignore_case(text, &q),
            Msg::Tool {
                name,
                input,
                output,
                ..
            } => {
                contains_ignore_case(name, &q)
                    || contains_ignore_case(&tool_summary(input), &q)
                    || contains_ignore_case(input, &q)
                    || output
                        .as_deref()
                        .is_some_and(|o| contains_ignore_case(o, &q))
            }
        })
        .map(|(i, _)| i)
        .collect()
}

pub(in crate::app) const CONTEXT_WARN_PCT: u32 = 80;
pub(in crate::app) const CONTEXT_DANGER_PCT: u32 = 95;

/// Cor do uso de contexto; `calm` é a cor de quem mostra, enquanto não há o que avisar.
pub(in crate::app) fn context_color(pct: u32, calm: Color32, p: &Palette) -> Color32 {
    if pct >= CONTEXT_DANGER_PCT {
        p.danger
    } else if pct >= CONTEXT_WARN_PCT {
        p.warning
    } else {
        calm
    }
}

pub(in crate::app) const HANDOFF_MAX: usize = 12_000;

#[cfg(test)]
pub(in crate::app) fn handoff_text(s: &store::Session) -> String {
    let b = handoff_bundle(s);
    compose_handoff_prompt(&b, "Siga de onde paramos.")
}

/// Coleta até 8 arquivos mais relevantes da sessão (editados primeiro, depois lidos) para o handoff.
pub(in crate::app) fn handoff_files(s: &store::Session) -> Vec<(String, bool)> {
    let (mut edited, mut read) = (Vec::new(), Vec::new());
    for m in &s.messages {
        let Msg::Tool {
            name,
            input,
            is_error: false,
            ..
        } = m
        else {
            continue;
        };
        let facts = ToolFacts::read(name, input);
        if is_edit_tool(name) {
            for f in facts.files {
                if !edited.contains(&f) {
                    edited.push(f);
                }
            }
        } else if ToolKind::from_name(name) == ToolKind::Read {
            for f in facts
                .files
                .into_iter()
                .chain(read_input_parts(input).map(|(p, _)| p))
            {
                if !read.contains(&f) {
                    read.push(f);
                }
            }
        }
    }
    let mut out: Vec<(String, bool)> = edited.into_iter().map(|f| (f, true)).collect();
    for f in read {
        if !out.iter().any(|(p, _)| p == &f) {
            out.push((f, false));
        }
    }
    out.truncate(8);
    out
}

#[cfg(test)]
pub(in crate::app) fn handoff_bundle(s: &store::Session) -> PendingHandoff {
    handoff_bundle_with_checkpoint(s, None)
}

pub(in crate::app) fn handoff_bundle_with_checkpoint(
    s: &store::Session,
    checkpoint: Option<&crate::slim::SessionHandoffSummary>,
) -> PendingHandoff {
    const HANDOFF_TAIL_WITH_CHECKPOINT: usize = 3_200;
    let md = conversation_markdown(s);
    let mut files = handoff_files(s);
    let summary = if let Some(cp) = checkpoint {
        for f in &cp.modified_files {
            if let Some(existing) = files.iter_mut().find(|(p, _)| p == f) {
                existing.1 = true;
            } else {
                files.insert(0, (f.clone(), true));
            }
        }
        for f in &cp.read_files {
            if !files.iter().any(|(p, _)| p == f) {
                files.push((f.clone(), false));
            }
        }
        files.truncate(12);
        let tail_budget = if cp.is_speculative || cp.entries_after <= 4 {
            HANDOFF_TAIL_WITH_CHECKPOINT
        } else {
            HANDOFF_MAX
                .saturating_sub(cp.summary.len())
                .max(HANDOFF_TAIL_WITH_CHECKPOINT)
        };
        let tail = if md.len() > tail_budget {
            crate::text_util::tail_bytes(&md, tail_budget, "…")
        } else {
            md
        };
        if tail.trim().is_empty() {
            cp.summary.trim().to_string()
        } else {
            format!(
                "[Resumo estruturado da sessão anterior]\n{}\n\n[Interações mais recentes]\n{}",
                cp.summary.trim(),
                tail.trim()
            )
        }
    } else if md.len() > HANDOFF_MAX {
        crate::text_util::tail_bytes(&md, HANDOFF_MAX, "(começo cortado)\n…")
    } else {
        md
    };
    PendingHandoff {
        from_sid: s.id,
        from_title: s.title.trim().to_string(),
        summary,
        files,
        expanded: false,
    }
}

/// Atualiza a janela de contexto da sessão selecionada e da telemetria ativa quando o modelo do
/// projeto muda (desde que a sessão não tenha `model_override` próprio).
impl App {
    pub(in crate::app) fn sync_session_context_window(
        &mut self,
        pid: u64,
        provider: Option<slim_tui::api::LoginProvider>,
        model_id: &str,
    ) -> Option<String> {
        let new_window = self.resolved_model_context_window(provider, model_id)?;
        let sid = self.store.selected_session?;
        let mut overflow_note = None;
        let mut updated_ctx = false;
        if let Some(sess) = self.store.session_mut(sid)
            && sess.project_id == pid
            && sess.model_override.is_none()
        {
            sess.context.1 = new_window;
            if sess.context.0 > new_window {
                overflow_note = Some(format!(
                    "O contexto atual (~{}k) excede a janela deste modelo ({}k): o Slim vai compactar em partes antes de enviar.",
                    sess.context.0.div_ceil(1000),
                    new_window / 1000
                ));
            }
            updated_ctx = true;
        }
        if updated_ctx && let Some((agent_sid, cwd)) = self.slim_session(sid) {
            let prov_key = provider
                .map(|pr| crate::accounts::meta(pr).store_key)
                .unwrap_or("");
            crate::slim::update_live_context_window(
                &cwd, &agent_sid, prov_key, model_id, new_window,
            );
        }
        overflow_note
    }
}

/// Prompt enviado ao motor na primeira mensagem de uma sessão criada via handoff.
pub(in crate::app) fn compose_handoff_prompt(h: &PendingHandoff, user_text: &str) -> String {
    let mut out = format!("Continuação da sessão \"{}\".", h.from_title);
    if !h.files.is_empty() {
        let list: Vec<String> = h
            .files
            .iter()
            .map(|(f, edited)| {
                if *edited {
                    format!("{f} (editado)")
                } else {
                    f.clone()
                }
            })
            .collect();
        out.push_str(&format!(
            "\n\nArquivos relevantes desta tarefa: {}",
            list.join(", ")
        ));
    }
    if !h.summary.trim().is_empty() {
        out.push_str(&format!("\n\nA conversa até aqui:\n\n{}", h.summary.trim()));
    }
    let ask = user_text.trim();
    if ask.is_empty() {
        out.push_str("\n\nSiga de onde paramos.");
    } else {
        out.push_str(&format!("\n\n{ask}"));
    }
    out
}

pub(in crate::app) fn auto_compact_status_text(auto_pct: u32) -> String {
    if auto_pct == 0 {
        "Compactação automática desativada".to_string()
    } else {
        format!("Compactação automática em {auto_pct}%")
    }
}

pub(in crate::app) fn auto_compact_tick_frac(auto_pct: u32) -> Option<f32> {
    (auto_pct > 0).then(|| (auto_pct as f32 / 100.0).clamp(0.05, 0.98))
}

pub(in crate::app) fn context_chip_tooltip(
    used: u64,
    window: u64,
    pct: u32,
    auto_pct: u32,
) -> String {
    format!(
        "Contexto: {} de {} tokens ({pct}%)\n{} · clique para abrir o painel",
        agent::int_br(used),
        agent::int_br(window),
        auto_compact_status_text(auto_pct),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_arrow_up_clamps_out_of_bounds_history_idx() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        for p in ["p1", "p2", "p3"] {
            st.session_mut(sid).unwrap().messages.push(Msg::User {
                text: p.into(),
                at_ms: 1,
                model: String::new(),
            });
        }
        let mut app = App::new(st, None, None);
        let ctx = crate::app::tests::headless();
        let _ = crate::app::tests::run_frame(&ctx, 0.0, |ui| {
            ui.memory_mut(|m| m.request_focus(composer_id()));
            app.composer_box(ui, Some(sid));
        });

        app.comp.history_idx = Some(2);
        app.composer = "p3".into();

        // Simulate rewind/truncate down to 1 prompt while history_idx was still Some(2).
        app.store.session_mut(sid).unwrap().messages.truncate(1);

        let up = vec![crate::app::tests::key_ev(
            Key::ArrowUp,
            egui::Modifiers::NONE,
        )];
        let mut out1 = ctx.run_ui(crate::app::tests::input(0.05, up), |ui| {
            app.composer_box(ui, Some(sid));
        });
        out1.textures_delta.clear();
        assert_eq!(app.comp.history_idx, Some(0));
        assert_eq!(app.composer, "p1");

        // Also test ArrowDown clamping when out-of-bounds.
        app.comp.history_idx = Some(5);
        app.comp.history_stash = "rascunho".into();
        let down = vec![crate::app::tests::key_ev(
            Key::ArrowDown,
            egui::Modifiers::NONE,
        )];
        let mut out2 = ctx.run_ui(crate::app::tests::input(0.10, down), |ui| {
            app.composer_box(ui, Some(sid));
        });
        out2.textures_delta.clear();
        assert_eq!(app.comp.history_idx, None);
        assert_eq!(app.composer, "rascunho");
    }

    #[test]
    fn composer_relative_attachment_thumb_resolves_and_survives_retain() {
        let dir = crate::util::TestDir::new("composer-rel-thumb");
        let img = egui::ColorImage::filled([8, 8], Color32::from_rgb(20, 120, 220));
        crate::save_png(&dir.path().join("img.png"), &img).unwrap();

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
        app.comp.attachments = vec!["img.png".into()];

        let expected_key = dir.path().join("img.png").to_string_lossy().into_owned();
        let ctx = crate::app::tests::headless();
        for t in [0.0, 0.05] {
            let _ = crate::app::tests::run_frame(&ctx, t, |ui| {
                app.composer_tray(ui, Some(sid), false);
            });
            assert!(
                app.comp
                    .attach_thumbs
                    .get(&expected_key)
                    .is_some_and(Option::is_some),
                "resolved relative attachment thumb must decode and survive retain on frame t={t}"
            );
        }
    }

    #[test]
    fn find_hits_zero_alloc_matches_ascii_and_pt_br_accents() {
        let msgs = vec![
            Msg::User {
                text: "Revisar AÇÃO de autenticação".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Assistant {
                text: "Tudo CONCLUÍDO com café e pão.".into(),
            },
            Msg::Tool {
                id: "1".into(),
                name: "Bash".into(),
                input: r#"{"command":"echo ÓTIMO"}"#.into(),
                output: Some("Saída: Órgão".into()),
                is_error: false,
                started_ms: 1,
                ended_ms: 2,
            },
            Msg::Thinking {
                text: "Verificando ASCII pure case".into(),
                at_ms: 1,
            },
        ];

        assert_eq!(find_hits(&msgs, "ação"), vec![0]);
        assert_eq!(find_hits(&msgs, "AUTENTICAÇÃO"), vec![0]);
        assert_eq!(find_hits(&msgs, "concluído"), vec![1]);
        assert_eq!(find_hits(&msgs, "CAFÉ"), vec![1]);
        assert_eq!(find_hits(&msgs, "ótimo"), vec![2]);
        assert_eq!(find_hits(&msgs, "órgão"), vec![2]);
        assert_eq!(find_hits(&msgs, "ascii PURE"), vec![3]);
        assert!(find_hits(&msgs, "   ").is_empty());
    }
}
