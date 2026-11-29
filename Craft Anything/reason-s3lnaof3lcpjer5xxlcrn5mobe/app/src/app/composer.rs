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
        // Altura do campo medida no quadro anterior: ele cresce com o texto e vira duas linhas na coluna estreita.
        let h_id = Id::unique("composer-height");
        let composer_h = ui.data(|d| d.get_temp::<f32>(h_id)).unwrap_or(80.0) + 28.0;
        let transcript_h = (ui.available_height() - composer_h).max(80.0);
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending);
        let side = ((full - col) / 2.0).max(16.0);
        // Ao trocar de sessão a conversa aparece suavemente, subindo alguns pixels.
        let t = self.view_t(ui.ctx());
        let reduce = self.store.settings.reduce_motion;
        // Pedido do botão "ir para o fim" (vale uma vez).
        let jump_id = ids::jump_to_end(sid);
        let jump = ui
            .data_mut(|d| d.remove_temp::<bool>(jump_id))
            .unwrap_or(false);
        let minimap_scroll_id = Id::unique(("minimap-scroll", sid));
        let minimap_scroll = ui.data_mut(|d| d.remove_temp::<f32>(minimap_scroll_id));
        // Auto-scroll cooperativo: qualquer rolagem para cima desengata na hora, sem brigar com o usuário.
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
        let mut pinned = *self.chat_pinned.get(&sid).unwrap_or(&true);
        if jump {
            pinned = true;
        } else if wheel_y > 0.0 {
            pinned = false;
        }
        let live = self.busy(sid) || self.tcache.stream_md.as_ref().is_some_and(|s| s.sid == sid);
        let smooth = live && !reduce;
        let follow = pinned && live && wheel_y <= 0.0;
        let initial_stick = pinned && !smooth;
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
            if let Some(y) = minimap_scroll {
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
                        // O aviso de agente parado fica no fim da conversa, junto do bloco que trabalha.
                        ui.add_space(theme::SPACE_M);
                        self.recover_card(ui, sid);
                        self.stall_notice(ui, sid);
                        ui.add_space(theme::SPACE_XL);
                    });
                });
                // Indo até um resultado da busca: seguir o fim não puxa a conversa de volta.
                let finding = self.tcache.find.as_ref().is_some_and(|f| f.scroll);
                if (follow && !finding) || jump {
                    let (end, _) = ui.allocate_exact_size(Vec2::new(1.0, 1.0), Sense::hover());
                    ui.scroll_to_rect(end, Some(Align::BOTTOM));
                }
                if let Some(f) = &mut self.tcache.find {
                    f.scroll = false;
                }
            });
            if self
                .backdrop
                .is_rich_on(&self.store.settings.backdrop, true)
            {
                // Com fundo rico ativo, evita faixas opacas de `p.page` sobre o papel de parede:
                // uma linha sutil marca o topo apenas quando a conversa rolou.
                if out.state.clamped_offset().y > 2.0 {
                    ui.painter().hline(
                        out.inner_rect.x_range(),
                        out.inner_rect.top(),
                        Stroke::new(1.0, self.theme.palette.border),
                    );
                }
            } else {
                scroll_fades_h(ui, &out, self.theme.palette.page, BIG_FADE);
            }
            let cur_off = out.state.clamped_offset().y;
            let cur_h = out.content_size.y;
            let hidden = (cur_h - cur_off - out.inner_rect.height()).max(0.0);
            let prev = self.chat_scroll_prev.insert(sid, (cur_off, cur_h));
            let next_pin = update_chat_pin(pinned, prev, cur_off, cur_h, hidden, wheel_y, jump);
            self.chat_pinned.insert(sid, next_pin);
            // Minimapa na borda direita em conversas longas: clique ou arraste para navegar.
            if cur_h > out.inner_rect.height() * 1.8
                && let (Some(layout), Some(sess)) =
                    (self.tcache.turn_layout.get(&sid), self.store.session(sid))
            {
                let find_hits_slice: &[usize] = if self.tcache.find.is_some() {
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
                let est_heights: Vec<f32> = layout
                    .segs
                    .iter()
                    .map(|seg| seg.height(col).unwrap_or(seg.last.1.max(48.0)))
                    .collect();
                let est_total = est_heights.iter().sum::<f32>().max(1.0);
                let mut entries = Vec::with_capacity(layout.segs.len());
                let mut y_acc = 0.0f32;
                for (seg, sh) in layout.segs.iter().zip(est_heights.iter()) {
                    if seg.from_user {
                        let start = seg.start as usize;
                        let end = start + seg.len as usize;
                        let preview = match sess.messages.get(start) {
                            Some(Msg::User { text, .. }) => minimap::first_line_preview(text, 90),
                            _ => String::new(),
                        };
                        let pos = find_hits_slice.partition_point(|&h| h < start);
                        let is_find_hit = find_hits_slice.get(pos).is_some_and(|&h| h < end);
                        entries.push(minimap::MinimapEntry {
                            y_frac: (y_acc / est_total).clamp(0.0, 1.0),
                            edited: seg.edited,
                            has_error: seg.has_error,
                            is_find_hit,
                            preview,
                            at_ms: seg.user_at,
                        });
                    }
                    y_acc += *sh;
                }
                if let Some(target_y) = minimap::paint_minimap(
                    ui,
                    &self.theme.palette,
                    Id::unique(("minimap", sid)),
                    out.inner_rect,
                    cur_off,
                    cur_h,
                    &entries,
                    store::local_offset_s(),
                    store::now_ms(),
                ) {
                    ui.data_mut(|d| d.insert_temp(minimap_scroll_id, target_y));
                    self.chat_pinned.insert(sid, false);
                    ui.ctx().request_repaint();
                }
            }
            // Longe do fim: um botão volta para lá e conta as mensagens que chegaram desde então.
            let p = self.theme.palette;
            let seen_id = Id::unique(("mensagens-vistas", sid));
            // O transcript acabou de contar (junto dos turnos); só conta de novo se a sessão mudou depois.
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
                ui.data_mut(|d| d.insert_temp(seen_id, count));
            }
            let seen = ui.data(|d| d.get_temp::<usize>(seen_id)).unwrap_or(count);
            let show = anim(ui, seen_id.with("botao"), hidden > 160.0);
            if show > 0.0 {
                let label = match count.saturating_sub(seen) {
                    0 => "Ir para o fim".to_string(),
                    1 => "1 mensagem nova".to_string(),
                    n => format!("{n} mensagens novas"),
                };
                let galley = ui.painter().layout_no_wrap(
                    label.clone(),
                    FontId::proportional(theme::FS_SMALL),
                    Color32::PLACEHOLDER,
                );
                let size = Vec2::new(galley.size().x + 44.0, 30.0);
                let pill_rise = if reduce { 0.0 } else { (1.0 - show) * 8.0 };
                let center = egui::pos2(
                    out.inner_rect.center().x,
                    out.inner_rect.bottom() - 14.0 - size.y / 2.0 + pill_rise,
                );
                let r = egui::Rect::from_center_size(center, size);
                let resp = ui.interact(r, seen_id.with("ir"), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                let h = anim(ui, resp.id.with("hover"), resp.hovered());
                let radius = CornerRadius::same((size.y / 2.0) as u8);
                let painter = ui.painter();
                let mut shadow = theme::shadow_float(&p).as_shape(r, radius);
                shadow.fill = shadow.fill.gamma_multiply(show);
                painter.add(shadow);
                painter.rect(
                    r,
                    radius,
                    p.raised.lerp_to_gamma(p.highlight, h).gamma_multiply(show),
                    Stroke::new(1.0, p.border.gamma_multiply(show)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(
                    egui::pos2(r.left() + 14.0, r.center().y - galley.size().y / 2.0),
                    galley,
                    p.ink.gamma_multiply(show),
                );
                paint_chevron(
                    painter,
                    egui::pos2(r.right() - 16.0, r.center().y),
                    1.0,
                    p.text2.gamma_multiply(show),
                );
                focus_ring(ui, &resp, r, radius.nw, &p);
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(jump_id, true));
                    ui.ctx().request_repaint();
                }
            }
        });
        ui.add_space(theme::SPACE_M);
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(col);
                let top = ui.cursor().top();
                self.dock(ui, sid);
                self.composer_box(ui, Some(sid));
                let h = ui.min_rect().bottom() - top;
                if ui.data(|d| d.get_temp::<f32>(h_id)) != Some(h) {
                    ui.data_mut(|d| d.insert_temp(h_id, h));
                    ui.ctx().request_repaint();
                }
            });
        });
    }

    pub(in crate::app) fn header(&mut self, ui: &mut Ui, sid: Option<u64>) {
        let p = self.theme.palette;
        self.drawn.header = true;
        // A margem de cima é a da sidebar: os ícones dos dois lados ficam na mesma linha.
        egui::Frame::new()
            .inner_margin(Margin {
                left: 18,
                right: 12,
                top: SIDEBAR_PAD_TOP,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_min_height(theme::ICON_BUTTON);
                ui.horizontal(|ui| {
                    // Sem a sidebar, os botões da janela ficam sobre o cabeçalho: ele começa depois deles,
                    // sinaliza atividade em segundo plano e dá atalho de nova sessão.
                    if self.store.settings.sidebar_collapsed {
                        // O trilho já cobre o começo deles.
                        ui.add_space((titlebar(ui.ctx()).1 - RAIL_W - 18.0).max(0.0));
                        let (mut n_run, mut n_attn, mut n_unread) = (0usize, 0usize, 0usize);
                        for s in self
                            .store
                            .sessions
                            .iter()
                            .filter(|s| !s.archived && Some(s.id) != sid)
                        {
                            if self.busy(s.id) {
                                n_run += 1;
                            }
                            if self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id) {
                                n_attn += 1;
                            }
                            if s.unread {
                                n_unread += 1;
                            }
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
                        let btn = icon_button(ui, "▯", &tip, &p);
                        if n_attn > 0 || n_run > 0 || n_unread > 0 {
                            let dot_c = if n_attn > 0 {
                                p.warning
                            } else if n_unread > 0 {
                                p.info
                            } else {
                                p.text2
                            };
                            let at = btn.rect.right_top() + Vec2::new(-5.0, 5.0);
                            ui.painter()
                                .circle(at, 3.0, dot_c, Stroke::new(1.5, p.page));
                        }
                        if btn.clicked() {
                            self.store.settings.sidebar_collapsed = false;
                            self.mark_dirty();
                        }
                        if let Some(pid) = self.selected_project_id()
                            && icon_button(ui, "＋", "Nova sessão (⌘ N)", &p).clicked()
                        {
                            self.new_session_in(pid);
                        }
                    }
                    let Some(id) = sid else { return };
                    let Some(s) = self.store.session(id) else {
                        return;
                    };
                    let title = s.title.clone();
                    let ctx_pair = (s.context.1 > 0).then_some(s.context);
                    // Trilha: projeto › sessão, só sem a sidebar (com ela aberta, o projeto já está à vista).
                    // O projeto abre o menu dele; o título renomeia com dois cliques.
                    let proj = if self.store.settings.sidebar_collapsed {
                        self.store.project(s.project_id).cloned()
                    } else {
                        None
                    };
                    if let Some(pr) = &proj {
                        let galley = ui.painter().layout_no_wrap(
                            elide_chars(&pr.name, 24),
                            FontId::proportional(theme::FS_UI),
                            Color32::PLACEHOLDER,
                        );
                        let (r, resp) = ui.allocate_exact_size(
                            Vec2::new(8.0 + PROJECT_DOT_W + galley.size().x + 8.0, 28.0),
                            Sense::click(),
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                true,
                                format!("Projeto: {}", pr.name),
                            )
                        });
                        let open = egui::Popup::is_id_open(
                            ui.ctx(),
                            egui::Popup::default_response_id(&resp),
                        );
                        let h = anim(ui, resp.id.with("hover"), resp.hovered() || open);
                        if h > 0.0 {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(theme::ROW_RADIUS),
                                p.hover.gamma_multiply(h),
                            );
                        }
                        // O mesmo ponto do projeto na sidebar.
                        ui.painter().circle_filled(
                            egui::pos2(r.left() + 8.0 + 3.5, r.center().y),
                            3.5,
                            project_tone(pr, &p),
                        );
                        ui.painter().galley(
                            egui::pos2(
                                r.left() + 8.0 + PROJECT_DOT_W,
                                r.center().y - galley.size().y / 2.0,
                            ),
                            galley,
                            p.text2.lerp_to_gamma(p.ink, h),
                        );
                        focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                        let resp = resp.on_hover_text(agent::short_path(&pr.path));
                        egui::Popup::menu(&resp).show(|ui| {
                            ui.set_width(ACTION_MENU_W);
                            self.project_menu(ui, pr);
                        });
                        // O "›" encosta nos dois lados: projeto e sessão leem como um caminho só.
                        ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                        let (cr, _) = ui.allocate_exact_size(Vec2::new(12.0, 28.0), Sense::hover());
                        paint_icon(ui.painter(), cr.center(), "›", 13.0, p.text3);
                        ui.add_space(-ui.spacing().item_spacing.x + 2.0);
                    }
                    // O anel de contexto só entra quando pesa; antes disso ele e o gasto da sessão ficam
                    // no menu "⋯". O modelo e o modo não aparecem aqui: já estão no campo, logo abaixo.
                    let ring =
                        ctx_pair.filter(|&(used, window)| used * 100 >= window * CTX_RING_FROM);
                    // À direita ficam os botões de ícone (um a mais nas sessões de swarm), o anel e o selo de worktree.
                    let has_lane_badge = self
                        .store
                        .session(id)
                        .is_some_and(|s| s.swarm.is_none() && s.work.is_some());
                    let buttons = if self.swarm_of(id).is_some() {
                        126.0
                    } else {
                        90.0
                    };
                    let text_w = (ui.available_width()
                        - buttons
                        - if ring.is_some() {
                            CTX_RING_W + 8.0
                        } else {
                            0.0
                        }
                        - if has_lane_badge { 150.0 } else { 0.0 })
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
                            title: title.clone(),
                            focus: true,
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Com o painel do swarm aberto, este botão troca para o painel do projeto.
                        let swarm_open = self.swarm_panel_shown();
                        let ws = self.store.settings.show_workspace && !swarm_open;
                        let tip = if ws {
                            "Esconder o painel do projeto"
                        } else {
                            "Mostrar o painel do projeto (arquivos, mudanças, terminal)"
                        };
                        if icon_toggle(ui, "◫", tip, &p, ws).clicked() {
                            self.store.settings.show_workspace = !ws;
                            self.swarm.ui.open = false;
                            self.mark_dirty();
                        }
                        if self.swarm_of(id).is_some()
                            && icon_toggle(
                                ui,
                                "◇",
                                if swarm_open {
                                    "Esconder o painel do swarm"
                                } else {
                                    "Mostrar o painel do swarm (quadro, agentes, grafo)"
                                },
                                &p,
                                swarm_open,
                            )
                            .clicked()
                        {
                            self.swarm.ui.open = !swarm_open;
                        }
                        let dots = icon_button(ui, "⋯", "Mais opções", &p);
                        egui::Popup::menu(&dots).show(|ui| {
                            ui.set_width(ACTION_MENU_W);
                            self.conversation_menu(ui, id);
                        });
                        if let Some((used, window)) = ring {
                            ui.add_space(theme::SPACE_M);
                            let pct = context_pct(used, window);
                            let color = context_color(pct, p.text3, &p);
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(CTX_RING_W, 20.0), Sense::hover());
                            paint_ctx_ring(
                                ui.painter(),
                                egui::pos2(r.left() + 7.0, r.center().y),
                                5.0,
                                (used as f32 / window as f32).clamp(0.0, 1.0),
                                color,
                                p.border,
                            );
                            ui.painter().text(
                                egui::pos2(r.left() + 17.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("{pct}%"),
                                FontId::proportional(theme::FS_CAPTION),
                                color,
                            );
                            resp.on_hover_text(format!(
                                "Contexto da conversa: {} de {} tokens ({pct}%)",
                                agent::int_br(used),
                                agent::int_br(window)
                            ));
                        }
                        if has_lane_badge {
                            ui.add_space(theme::SPACE_S);
                            self.lane_header_badge(ui, id);
                        }
                    });
                });
            });
    }

    /// Bandeja acima do campo de mensagem: o que acompanha a conversa (swarm, a linha de chips do
    /// trabalho em andamento, revisão, avisos) e, por último, o que espera a sua resposta, numa peça só
    /// que sai de trás do campo, com um fio entre as linhas. Cada faixa desenha só o conteúdo
    /// (`dock_row`) e não ocupa nada quando não tem o que mostrar.
    pub(in crate::app) fn dock(&mut self, ui: &mut Ui, sid: u64) {
        const STRIPS: [fn(&mut App, &mut Ui, u64); 7] = [
            App::swarm_strip,
            App::work_strip,
            App::review_strip,
            App::context_notice,
            App::mode_transition_notice,
            App::pause_card,
            App::ask_card,
        ];
        let p = self.theme.palette;
        // Quanto a bandeja entra por baixo do campo: o raio dele, para os cantos se encontrarem.
        let tuck = theme::COMPOSER_RADIUS;
        let top = CornerRadius {
            nw: theme::CARD_RADIUS,
            ne: theme::CARD_RADIUS,
            sw: 0,
            se: 0,
        };
        let mut tray = egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(top)
            .inner_margin(Margin {
                bottom: tuck as i8,
                ..Margin::ZERO
            })
            .begin(ui);
        // Onde cada faixa visível termina: entre uma e a seguinte passa o fio.
        let mut ends = Vec::new();
        {
            let ui = &mut tray.content_ui;
            ui.set_width(ui.available_width());
            let inner = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.y = 0.0;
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
        }
        // Nenhuma faixa à vista: a bandeja não existe (a moldura preparada é descartada).
        if ends.pop().is_none() {
            return;
        }
        let r = tray.end(ui).rect;
        for y in ends {
            ui.painter()
                .hline(r.x_range(), y, Stroke::new(1.0, p.border));
        }
        ui.add_space(-f32::from(tuck) - ui.spacing().item_spacing.y);
    }

    pub(in crate::app) fn new_session_screen(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.header(ui, None);
        let t = self.view_t(ui.ctx());
        ui.multiply_opacity(t);
        // A mesma coluna da conversa: o campo não muda de largura ao enviar a primeira mensagem.
        let w = chat_col(ui.available_width(), self.slide_pending);
        let side = ((ui.available_width() - w) / 2.0).max(16.0);
        // O bloco (marca, campo, sugestões e recentes) fica no centro que o olho percebe, um
        // pouco acima do meio da tela.
        ui.add_space((ui.available_height() * 0.28 - 60.0).max(24.0) + (1.0 - t) * PAGE_RISE_PX);
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(w);
                if self.store.projects.is_empty() {
                    // Mesmo desenho da tela com projetos: marca em cima e, no lugar do campo de
                    // mensagem, um cartão do mesmo tamanho que abre a escolha da pasta.
                    ui.horizontal(|ui| wordmark_large(ui, &p));
                    ui.add_space(theme::SPACE_L);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            "Escolher a pasta do projeto",
                        )
                    });
                    // Arrastando algo sobre a janela: o cartão vira a área de soltar (borda tracejada).
                    let dragging = ui.input(|i| !i.raw.hovered_files.is_empty());
                    let h = anim(ui, resp.id.with("hover"), resp.hovered() || dragging);
                    let fill = if resp.is_pointer_button_down_on() {
                        p.raised.lerp_to_gamma(p.ink, 0.06)
                    } else {
                        p.raised
                    };
                    if dragging {
                        ui.painter().rect_filled(
                            r,
                            CornerRadius::same(theme::COMPOSER_RADIUS),
                            fill,
                        );
                        let stroke = Stroke::new(1.5, p.accent);
                        ui.painter().extend(egui::Shape::dashed_line(
                            &rounded_rect_points(r.shrink(0.75), theme::COMPOSER_RADIUS as f32),
                            stroke,
                            5.0,
                            4.0,
                        ));
                    } else {
                        ui.painter().rect(
                            r,
                            CornerRadius::same(theme::COMPOSER_RADIUS),
                            fill,
                            Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h)),
                            egui::StrokeKind::Inside,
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
                    ui.painter().text(
                        r.left_center() + Vec2::new(52.0, -9.0),
                        egui::Align2::LEFT_CENTER,
                        title,
                        FontId::proportional(theme::FS_READ),
                        p.ink,
                    );
                    ui.painter().text(
                        r.left_center() + Vec2::new(52.0, 10.0),
                        egui::Align2::LEFT_CENTER,
                        sub,
                        FontId::proportional(theme::FS_SMALL),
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
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.open_new_project();
                    }
                    return;
                }
                ui.horizontal(|ui| wordmark_large(ui, &p));
                ui.add_space(theme::SPACE_L);
                self.composer_box(ui, None);
                if self.composer.trim().is_empty() && self.comp.attachments.is_empty() {
                    self.starters(ui);
                }
                // Com a sidebar aberta, as sessões do projeto já estão nela.
                if self.store.settings.sidebar_collapsed {
                    self.recent_sessions(ui);
                }
            });
        });
    }

    /// Embaixo do campo vazio da tela nova: pedidos comuns para começar com um clique. O texto
    /// vai para o campo (não é enviado), para ajustar antes.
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
        items.push(("◇", "Monte um swarm", "/swarm "));
        ui.add_space(theme::SPACE_L);
        let rich_bg = self
            .backdrop
            .is_rich_on(&self.store.settings.backdrop, false);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (glyph, label, text) in items {
                let tip = if text.starts_with(SWARM_COMMAND) { "Começa a mensagem com /swarm: descreva a tarefa e esta sessão vira o coordenador de uma equipe de agentes" } else { text };
                // Sobre um fundo rico, os botões de sugestão ganham superfície leve para manter contraste.
                let kind = if rich_bg { Kind::Secondary } else { Kind::Ghost };
                if Btn::new(label, kind).small().icon(glyph, p.text3).show(ui, &p).on_hover_text(tip).clicked() {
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
            let name = workspace::git_branch(&dir);
            self.comp.branch = Some((dir, Instant::now(), name));
        }
        self.comp.branch.as_ref().and_then(|(_, _, b)| b.clone())
    }

    /// Embaixo do campo da tela nova: as sessões mais recentes do projeto escolhido, para
    /// retomar uma conversa em vez de começar outra.
    pub(in crate::app) fn recent_sessions(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        // Pela última vez que a pessoa escreveu: as que estão rodando não trocam de lugar.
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
        let recent: Vec<(u64, String, u64, bool, bool)> = latest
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
            ui.label(
                RichText::new("Continuar de onde parou")
                    .size(theme::FS_SMALL)
                    .color(p.text3),
            );
        });
        ui.add_space(theme::SPACE_XS);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (id, title, at, unread, failed) in recent {
            let (r, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, title.as_str())
            });
            let h = anim(ui, resp.id.with("hover"), resp.hovered());
            if h > 0.0 {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(theme::ROW_RADIUS),
                    p.hover.gamma_multiply(h),
                );
            }
            // Sem ícone repetido: o título alinha com o rótulo, e só o que muda aparece (não lida, erro).
            let when = store::relative_time(at, now);
            let mut right = ui
                .painter()
                .text(
                    r.right_center() - Vec2::new(ROW_PAD, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    &when,
                    FontId::proportional(theme::FS_SMALL),
                    p.text3,
                )
                .left();
            if self.asks.contains_key(&id) || self.paused.contains_key(&id) {
                // Parado esperando uma resposta sua (um pedido, ou a conexão pausada esperando
                // "Tentar de novo"): é o que mais pede atenção.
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
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.select_session(id);
            }
        }
    }

    /// Seletor de projeto da tela de nova sessão: a pasta, neutra, e o nome do projeto atual; o
    /// menu lista os projetos com a pasta de cada um.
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
        let galley = ui.painter().layout_no_wrap(
            elide_chars(&name, 24),
            FontId::proportional(theme::FS_UI),
            Color32::PLACEHOLDER,
        );
        let w = 6.0 + ICON + 7.0 + galley.size().x + 6.0 + 14.0 + 6.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, H), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Projeto: {name}"))
        });
        if ui.is_rect_visible(r) {
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let h = anim(ui, resp.id.with("hover"), resp.hovered() || open);
            let fill = if resp.is_pointer_button_down_on() {
                p.border
            } else {
                p.hover.gamma_multiply(h)
            };
            ui.painter()
                .rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), fill);
            paint_icon(
                ui.painter(),
                egui::pos2(r.left() + 6.0 + ICON / 2.0, r.center().y),
                "📁",
                14.0,
                p.text3.lerp_to_gamma(p.text2, h),
            );
            let x = r.left() + 6.0 + ICON + 7.0;
            let text_w = galley.size().x;
            ui.painter().galley(
                egui::pos2(x, r.center().y - galley.size().y / 2.0),
                galley,
                p.text2.lerp_to_gamma(p.ink, h),
            );
            paint_icon(
                ui.painter(),
                egui::pos2(x + text_w + 6.0 + 7.0, r.center().y),
                "updown",
                13.0,
                p.text3.lerp_to_gamma(p.ink, h),
            );
            focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, &p);
        }
        let resp = resp.on_hover_text("Projeto desta sessão");
        let projects: Vec<(u64, String, String)> = self
            .store
            .projects
            .iter()
            .map(|x| (x.id, x.name.clone(), agent::short_path(&x.path)))
            .collect();
        egui::Popup::menu(&resp)
            .align(egui::RectAlign::BOTTOM_START)
            .gap(10.0)
            .show(|ui| {
                ui.set_width(300.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.add_space(theme::SPACE_M);
                    ui.label(
                        RichText::new("Projetos")
                            .size(theme::FS_SMALL)
                            .color(p.text3),
                    );
                });
                let out = egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (id, n, path) in &projects {
                            let (r, row) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 46.0),
                                Sense::click(),
                            );
                            let on = *id == pid;
                            row.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::RadioButton,
                                    true,
                                    on,
                                    n.as_str(),
                                )
                            });
                            ax_clip(ui, &row);
                            let h = anim(ui, row.id.with("hover"), row.hovered());
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(theme::ROW_RADIUS),
                                if row.is_pointer_button_down_on() {
                                    p.border
                                } else {
                                    p.hover.gamma_multiply(h)
                                },
                            );
                            let max_w = r.width() - 12.0 - 34.0;
                            paint_elided(
                                ui.painter(),
                                egui::pos2(r.left() + 12.0, r.top() + 15.0),
                                n,
                                theme::medium(theme::FS_UI),
                                p.ink,
                                max_w,
                            );
                            // O caminho corta no meio: o nome da pasta, no fim, continua à vista.
                            let font = FontId::proportional(theme::FS_SMALL);
                            let shown = fit_middle(ui.painter(), path, &font, max_w);
                            paint_elided(
                                ui.painter(),
                                egui::pos2(r.left() + 12.0, r.top() + 32.0),
                                &shown,
                                font,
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
        let p = self.theme.palette;
        self.drawn.composer = true;
        let running = sid.is_some_and(|s| self.busy(s));
        let pid = self.selected_project_id();
        let edit_id = composer_id();
        if std::mem::take(&mut self.comp.focus) {
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        let has_focus = ui.memory(|m| m.has_focus(edit_id));
        let ime_id = edit_id.with("ime-preedit");
        let mut ime_preedit = ui.data(|d| d.get_temp::<bool>(ime_id)).unwrap_or(false);
        let mut ime_event_now = false;
        ui.input(|i| {
            for e in &i.events {
                if let egui::Event::Ime(ev) = e {
                    #[allow(deprecated)]
                    match ev {
                        egui::ImeEvent::Preedit { text, .. } => {
                            ime_event_now = true;
                            ime_preedit = !text.is_empty();
                        }
                        egui::ImeEvent::Commit(_) => {
                            ime_event_now = true;
                            ime_preedit = false;
                        }
                        egui::ImeEvent::Disabled => ime_preedit = false,
                        _ => {}
                    }
                }
            }
        });
        if !has_focus {
            ime_preedit = false;
        }
        ui.data_mut(|d| d.insert_temp(ime_id, ime_preedit));
        let ime_active = ime_preedit || ime_event_now;
        // Pré-aquece as skills do projeto em segundo plano assim que o campo ganha foco: ao digitar "/"
        // a lista já está pronta na memória, sem pausa nem salto de altura.
        if has_focus && let Some(pid) = pid {
            let _ = self.project_skills(pid);
        }
        // Menu de "/" e "@": segue aberto com o mouse sobre ele (clicar nele tira o foco do campo).
        let over_menu = self.comp.cmd_menu_rect.is_some_and(|r| {
            ui.input(|i| i.pointer.hover_pos())
                .is_some_and(|at| r.contains(at))
        });
        let mut menu = match pid {
            Some(pid) if has_focus || over_menu => self.composer_menu(ui.ctx(), sid, pid),
            _ => None,
        };
        let rows = menu.as_ref().map_or(0, ComposerMenu::rows);
        if let Some(m) = &menu {
            // Com linhas para escolher, ↑ ↓ andam por elas e Enter puro (ou Tab) escolhe em vez de enviar.
            // Shift+Enter nunca é capturado aqui, para continuar quebrando linha normalmente.
            let up = !ime_active && rows > 0 && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowUp);
            let down =
                !ime_active && rows > 0 && consume_exact_key(ui, egui::Modifiers::NONE, Key::ArrowDown);
            let pick = !ime_active
                && rows > 0
                && (consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter)
                    || consume_exact_key(ui, egui::Modifiers::NONE, Key::Tab));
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
        // ⌥ Enter com o agente trabalhando: manda agora, sem esperar ele acabar (como no terminal).
        let mut steer_now = has_focus
            && !ime_active
            && rows == 0
            && running
            && consume_exact_key(ui, egui::Modifiers::ALT, Key::Enter);
        // Enter puro envia; Shift+Enter passa direto para o TextEdit::multiline e insere quebra de linha.
        let mut send = false;
        if has_focus
            && !ime_active
            && rows == 0
            && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter)
        {
            if sid.is_some_and(|s| self.awaits_subagents(s)) {
                steer_now = true;
            } else {
                send = true;
            }
        }
        let composer_before = self.composer.clone();
        if std::mem::take(&mut self.cycle_mode)
            && let Some(pid) = pid
        {
            self.cycle_autonomy(sid, pid);
        }
        let in_session = sid.is_some();
        let has_handoff = sid.is_some_and(|s| self.handoffs.contains_key(&s));
        let dropping = pid.is_some() && ui.input(|i| !i.raw.hovered_files.is_empty());
        let hint = if dropping {
            "Solte para anexar à mensagem"
        } else if running {
            "Orientar o agente…"
        } else if has_handoff {
            "Próximo passo (ou Enter para continuar de onde parou)…"
        } else if in_session {
            "Responder ao agente…"
        } else {
            "Descreva a tarefa para o agente…"
        };
        let font = FontId::proportional(theme::FS_READ);
        // Pílula de uma linha só quando o texto cabe nela; anexos, contexto herdado, quebras de linha,
        // texto longo ou a coluna estreita (painel aberto) usam o campo de várias linhas.
        let text_w = (ui.available_width() - COMPOSER_CONTROLS_W).max(120.0);
        // `/swarm <tarefa>` numa sessão que ainda não é de swarm: a etiqueta avisa o que vai acontecer.
        let swarm_tag = swarm::swarm_task(&self.composer).is_some()
            && !sid.is_some_and(|s| self.store.session(s).is_some_and(|x| x.swarm.is_some()));
        let subagents_tag = !swarm_tag && subagents::subagents_task(&self.composer).is_some();
        let fits = self.comp.attachments.is_empty()
            && !has_handoff
            && !swarm_tag
            && !subagents_tag
            && !self.composer.contains('\n')
            && self.composer.len() < 400
            && ui
                .painter()
                .layout_no_wrap(self.composer.clone(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
                <= text_w - 8.0;
        let one_line = in_session && ui.available_width() >= COMPOSER_PILL_MIN_W && fits;
        // Raio fixo: o contorno não muda de forma quando o texto quebra para a segunda linha.
        let radius = theme::COMPOSER_RADIUS;
        let focus = anim(ui, edit_id.with("focus"), has_focus);
        let drop_t = anim(ui, edit_id.with("drop"), dropping);
        let stroke = p
            .border
            .lerp_to_gamma(p.border_strong, focus)
            .lerp_to_gamma(p.accent, drop_t);
        let shadow = theme::shadow_float(&p);
        let margin = if one_line {
            Margin::same(7)
        } else {
            Margin {
                left: 7,
                right: 10,
                top: 10,
                bottom: 10,
            }
        };
        let mut remove = None;
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
            let job = composer_layout_job(buf.as_str(), wrap_width, &font, &p);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let out = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(radius))
            .shadow(shadow)
            .inner_margin(margin)
            .show(ui, |ui| {
                // O texto começa 16 px depois da borda, alinhado à parte visível do ícone "+".
                let mut text_edit = |ui: &mut Ui, text: &mut String, rows: usize, width: f32, min_h: f32, inset: f32| {
                    ui.add(
                        TextEdit::multiline(text)
                            .id(edit_id)
                            .hint_text(RichText::new(hint).font(font.clone()).color(p.text3))
                            .frame(egui::Frame::NONE.inner_margin(Margin { left: inset as i8, right: 4, top: 0, bottom: 0 }))
                            .desired_rows(rows)
                            .desired_width(width)
                            .min_size(Vec2::new(0.0, min_h))
                            .align(egui::Align2::LEFT_CENTER)
                            .font(font.clone())
                            .layouter(&mut layouter),
                    )
                };
                if !self.comp.attach_thumbs.is_empty() {
                    self.comp
                        .attach_thumbs
                        .retain(|k, _| self.comp.attachments.iter().any(|a| a == k));
                }
                eased_height(ui, Id::unique(("composer-anim", sid)), |ui| {
                    if one_line {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            self.attach_button(ui, pid);
                            text_edit(ui, &mut self.composer, 1, text_w, theme::CONTROL_H, 2.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                send |= self.composer_controls(ui, sid, running, pid);
                            });
                        });
                    } else {
                        if swarm_tag {
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 0, top: 0, bottom: 8 }).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, resp) = ui.allocate_exact_size(Vec2::new(tag_width(ui.painter(), "swarm"), TAG_H), Sense::hover());
                                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, "Modo swarm: esta mensagem começa uma equipe de agentes"));
                                    paint_tag(ui.painter(), r.left_center(), "swarm", p.text2, p.border);
                                    ui.label(RichText::new("Esta sessão vira o coordenador de uma equipe de agentes.").size(theme::FS_SMALL).color(p.text2));
                                });
                            });
                        }
                        if subagents_tag {
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 0, top: 0, bottom: 8 }).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, resp) = ui.allocate_exact_size(Vec2::new(tag_width(ui.painter(), "subagents"), TAG_H), Sense::hover());
                                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, "Subagentes paralelos: esta mensagem paraleliza a tarefa com subagentes avulsos"));
                                    paint_tag(ui.painter(), r.left_center(), "subagents", p.text2, p.border);
                                    ui.label(RichText::new("O agente vai paralelizar esta tarefa com até 6 subagentes avulsos nesta conversa.").size(theme::FS_SMALL).color(p.text2));
                                });
                            });
                        }
                        if !self.comp.attachments.is_empty() {
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 0, top: 0, bottom: 10 }).show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                                    for (i, a) in self.comp.attachments.iter().enumerate() {
                                        if attachment_pill(ui, &p, a, &mut self.comp.attach_thumbs).clicked() {
                                            remove = Some(i);
                                        }
                                    }
                                });
                            });
                        }
                        if let Some(cur_sid) = sid
                            && let Some(h) = self.handoffs.get_mut(&cur_sid)
                        {
                            let mut drop_handoff = false;
                            let mut open_origin = false;
                            let origin_id = h.from_sid;
                            egui::Frame::NONE.inner_margin(Margin { left: TEXT_INSET as i8, right: 4, top: 0, bottom: 8 }).show(ui, |ui| {
                                egui::Frame::new()
                                    .fill(p.surface)
                                    .stroke(Stroke::new(1.0, p.border))
                                    .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(RichText::new("↳").size(theme::FS_SMALL).color(p.text3));
                                            let files_lbl = if h.files.is_empty() {
                                                String::new()
                                            } else {
                                                format!(" · {}", plural(h.files.len(), "arquivo", "arquivos"))
                                            };
                                            let title = format!("Contexto de \"{}\"{files_lbl}", elide_chars(&h.from_title, 34));
                                            let lbl = ui.add(egui::Label::new(RichText::new(title).size(theme::FS_SMALL).color(p.text2)).truncate().sense(Sense::click()));
                                            if lbl.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Voltar para a conversa de origem").clicked() {
                                                open_origin = true;
                                            }
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                if text_link(ui, "×", theme::FS_SMALL, &p).on_hover_text("Remover o contexto herdado").clicked() {
                                                    drop_handoff = true;
                                                }
                                                let toggle_lbl = if h.expanded { "Ocultar" } else { "Ver" };
                                                if text_link(ui, toggle_lbl, theme::FS_CAPTION, &p).clicked() {
                                                    h.expanded = !h.expanded;
                                                }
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
                                            let preview = elide_chars(h.summary.trim(), 420);
                                            ui.add(egui::Label::new(RichText::new(preview).size(theme::FS_CAPTION).color(p.text3)).wrap());
                                        }
                                    });
                            });
                            if drop_handoff {
                                self.handoffs.remove(&cur_sid);
                                if let Some(s) = self.store.session_mut(cur_sid) {
                                    s.continued_from = None;
                                }
                            } else if open_origin && self.store.session(origin_id).is_some() {
                                self.select_session(origin_id);
                            }
                        }
                        let out = egui::ScrollArea::vertical().id_salt("composer-scroll").max_height(COMPOSER_MAX_H).auto_shrink([false, true]).show(ui, |ui| {
                            text_edit(ui, &mut self.composer, if in_session { 1 } else { 2 }, f32::INFINITY, 0.0, TEXT_INSET);
                        });
                        scroll_fades(ui, &out, p.raised);
                        ui.add_space(theme::SPACE_M);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            self.attach_button(ui, pid);
                            if !in_session {
                                self.project_switch(ui);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                send |= self.composer_controls(ui, sid, running, pid);
                                // Ao lado do projeto, no espaço que sobra: o branch do git onde o agente vai trabalhar.
                                if !in_session
                                    && let Some(pid) = pid
                                    && let Some(b) = self.project_branch(pid)
                                {
                                    branch_tag(ui, &p, ui.available_rect_before_wrap(), &b);
                                }
                            });
                        });
                    }
                });
            });
        let r = out.response.rect;
        if drop_t > 0.0 {
            ui.painter().extend(egui::Shape::dashed_line(
                &rounded_rect_points(r.shrink(0.5), radius as f32),
                Stroke::new(1.5, p.accent.gamma_multiply(drop_t)),
                5.0,
                4.0,
            ));
            if dropping {
                let tag = "Solte para anexar";
                let tw = tag_width(ui.painter(), tag);
                paint_tag(
                    ui.painter(),
                    egui::pos2(r.right() - tw - 12.0, r.top()),
                    tag,
                    p.ink,
                    p.menu,
                );
            }
        }
        self.comp.rect = Some(r);
        // Se o texto mudou neste quadro (ex.: acabou de digitar "/" ou "@"), atualiza o menu no mesmo
        // quadro para aparecer instantaneamente sem atraso de 1 frame.
        if self.composer != composer_before
            && let Some(pid) = pid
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
        match &menu {
            Some(m) if self.comp.cmd_hidden.is_none() => {
                if let Some(pick) = self.composer_menu_ui(ui.ctx(), r, m) {
                    self.apply_menu_pick(ui.ctx(), m, pick);
                }
            }
            _ => self.comp.cmd_menu_rect = None,
        }
        let rounding = CornerRadius::same(radius);
        if p.dark {
            // Luz de 1 px na borda de cima: o campo parece um pouco acima do fundo.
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
        // As dicas de teclado ajudam no começo e depois só ocupam espaço. Aparecem com o campo
        // em foco (é quando as teclas valem); o lugar delas fica, para nada pular.
        if !in_session && self.store.settings.sent_count < HINTS_UNTIL {
            ui.add_space(theme::SPACE_L);
            ui.horizontal(|ui| {
                ui.multiply_opacity(focus);
                ui.add_space(theme::SPACE_L);
                key_hint(ui, "Enter", "envia", &p);
                ui.add_space(theme::SPACE_XL);
                key_hint(ui, "⇧ Enter", "nova linha", &p);
                ui.add_space(theme::SPACE_XL);
                key_hint(ui, "⇧ Tab", "troca o modo", &p);
            });
        }
        if steer_now && let Some(s) = sid {
            let text = self.message_text();
            if !text.is_empty() && self.steer(s, text) {
                self.composer.clear();
                self.comp.attachments.clear();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
        if send {
            if running {
                // Igual ao original: dá para escrever enquanto trabalha; envia quando terminar.
                // Os comandos que o Slim atende no meio da execução rodam já (como no terminal).
                if let Some(s) = sid {
                    let text = self.message_text();
                    if !text.is_empty() {
                        let sent = match self.command_while_running(s, &text) {
                            Some(done) => done,
                            None => {
                                self.queue_held.remove(&s);
                                self.enqueue(s, text);
                                true
                            }
                        };
                        if sent {
                            self.composer.clear();
                            self.comp.attachments.clear();
                        }
                    }
                }
            } else {
                self.submit_composer();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
    }

    /// O que o menu do campo oferece agora: comandos (o texto começa com "/") ou arquivos do
    /// projeto (a palavra no cursor começa com "@"). None sem menu.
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
            // Numa sessão que já é de swarm, o /swarm não faz nada de novo.
            let swarm_ok =
                !sid.is_some_and(|s| self.store.session(s).is_some_and(|x| x.swarm.is_some()));
            let q = q.to_lowercase();
            // O /compact resume uma conversa que já existe.
            let offered = |name: &str| {
                (swarm_ok || name != SWARM_COMMAND) && (sid.is_some() || name != COMPACT_COMMAND)
            };
            let mut cmds: Vec<(String, String)> = SLASH_COMMANDS
                .iter()
                .filter(|(name, _)| offered(name) && name[1..].starts_with(&q))
                .map(|(n, d)| (n.to_string(), d.to_string()))
                .collect();
            // As skills do projeto, que o Slim roda com "/nome tarefa" (como no terminal).
            if let Some(skills) = self.project_skills(pid) {
                for (name, about) in skills.iter() {
                    if name.to_lowercase().starts_with(&q)
                        && !cmds.iter().any(|(c, _)| c[1..] == **name)
                    {
                        cmds.push((format!("/{name}"), about.clone()));
                    }
                }
            }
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
            .map(|f| self.mention_matches(f, &query))
            .unwrap_or_default();
        Some(ComposerMenu::Mention {
            range,
            query,
            hits,
            loading: files.is_none(),
        })
    }

    /// Skills do projeto para o menu "/" (nome, descrição), lidas fora da tela e guardadas por um
    /// tempo. None enquanto a primeira leitura não chega.
    pub(in crate::app) fn project_skills(
        &mut self,
        pid: u64,
    ) -> Option<std::sync::Arc<Vec<(String, String)>>> {
        let dir = self.store.project(pid)?.path.clone();
        if let Some(rx) = &self.comp.skills_rx {
            match rx.try_recv() {
                Ok((d, skills)) => {
                    self.comp.skills_index = Some((d, Instant::now(), std::sync::Arc::new(skills)));
                    self.comp.skills_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.comp.skills_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let fresh = self
            .comp
            .skills_index
            .as_ref()
            .is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && self.comp.skills_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let d = dir.clone();
            let started = std::thread::Builder::new()
                .name("skills-do-projeto".into())
                .spawn(move || {
                    let skills = crate::slim::workspace_skills(&d);
                    let _ = tx.send((d, skills));
                    crate::agent::wake();
                });
            if started.is_ok() {
                self.comp.skills_rx = Some(rx);
            }
        }
        self.comp
            .skills_index
            .as_ref()
            .filter(|(d, ..)| *d == dir)
            .map(|(_, _, s)| s.clone())
    }

    /// Arquivos do projeto para o "@", lidos fora da tela e guardados por um tempo. None enquanto
    /// a primeira leitura não chega.
    pub(in crate::app) fn project_index(
        &mut self,
        ctx: &egui::Context,
        pid: u64,
    ) -> Option<std::sync::Arc<Vec<String>>> {
        let dir = self.store.project(pid)?.path.clone();
        if self.fs_kind(&dir) != FsKind::Dir {
            return Some(std::sync::Arc::new(Vec::new()));
        }
        if let Some((d, files)) = self.comp.files_rx.poll() {
            self.comp.files_gen = self.comp.files_gen.wrapping_add(1);
            self.comp.files_index = Some((d, Instant::now(), std::sync::Arc::new(files)));
        }
        let fresh = self
            .comp
            .files_index
            .as_ref()
            .is_some_and(|(d, at, _)| *d == dir && at.elapsed() < FILES_INDEX_TTL);
        if !fresh && !self.comp.files_rx.is_busy() {
            let d = dir.clone();
            self.comp.files_rx.spawn(ctx, move || {
                let files = workspace::project_files(&d, FILES_INDEX_MAX);
                (d, files)
            });
        }
        self.comp
            .files_index
            .as_ref()
            .filter(|(d, ..)| *d == dir)
            .map(|(_, _, f)| f.clone())
    }

    pub(in crate::app) fn mention_matches(
        &mut self,
        files: &std::sync::Arc<Vec<String>>,
        q: &str,
    ) -> Vec<String> {
        if files.is_empty() {
            return Vec::new();
        }
        let key = self.comp.files_gen;
        if self.comp.mention_hits.0 != key || self.comp.mention_hits.1 != q {
            self.comp.mention_hits = (
                key,
                q.to_string(),
                workspace::match_files(files, q, MENTION_ROWS),
            );
        }
        self.comp.mention_hits.2.clone()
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
        let list_h = (menu.rows().max(1) as f32 * (row_h + 2.0)).min(MENU_LIST_MAX_H);
        let tall = list_h + 30.0 + 2.0 * theme::MENU_MARGIN as f32 + 8.0;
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
        let nav = &mut self.comp.cmd_nav;
        let area = egui::Area::new(ids::composer_menu())
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .pivot(pivot)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let note = |ui: &mut Ui, text: &str| {
                        ui.horizontal(|ui| {
                            ui.set_height(theme::ROW_H);
                            ui.add_space(MENU_PAD);
                            ui.label(RichText::new(text).size(theme::FS_SMALL).color(p.text3));
                        });
                    };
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
                                        note(ui, &text);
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
                    ui.add_space(theme::SPACE_XXS);
                    menu_rule(ui, &p);
                    menu_footer(ui, |ui| {
                        key_hint(ui, "↑ ↓", "navegar", &p);
                        ui.add_space(theme::SPACE_M);
                        key_hint(ui, "Enter", "escolher", &p);
                        ui.add_space(theme::SPACE_M);
                        key_hint(ui, "Esc", "fechar", &p);
                    });
                });
            });
        self.comp.cmd_menu_rect = Some(area.response.rect);
        pick
    }

    /// Escolha no menu do campo: o comando entra no lugar do que foi digitado; o arquivo entra
    /// como "@caminho " no lugar do "@busca". O foco volta para o campo, com o cursor depois.
    pub(in crate::app) fn apply_menu_pick(
        &mut self,
        ctx: &egui::Context,
        menu: &ComposerMenu,
        pick: MenuPick,
    ) {
        let caret = match (menu, pick) {
            (_, MenuPick::Command(name)) => {
                self.composer = format!("{name} ");
                self.composer.chars().count()
            }
            (ComposerMenu::Mention { range, .. }, MenuPick::File(f)) => {
                let ok = range.end <= self.composer.len()
                    && self.composer.is_char_boundary(range.start)
                    && self.composer.is_char_boundary(range.end);
                if !ok {
                    return;
                }
                let put = format!("@{f} ");
                self.composer.replace_range(range.clone(), &put);
                self.composer[..range.start].chars().count() + put.chars().count()
            }
            (ComposerMenu::Slash(_), MenuPick::File(_)) => return,
        };
        let mut st = egui::text_edit::TextEditState::load(ctx, composer_id()).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(caret),
        )));
        st.store(ctx, composer_id());
        ctx.memory_mut(|m| m.request_focus(composer_id()));
        self.comp.cmd_menu_rect = None;
    }

    /// Barra da busca na conversa (⌘F): campo integrado, "2 de 5", anterior/próximo e fechar.
    /// Enter vai ao próximo, ⇧ Enter ao anterior, Esc fecha.
    pub(in crate::app) fn find_bar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let Some(f) = &mut self.tcache.find else {
            return;
        };
        let mut close = false;
        // A barra começa onde a conversa começa (mesma conta da coluna em `chat_column`).
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending);
        let side = ((full - col) / 2.0).max(16.0);
        egui::Frame::new()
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
                    let focused = ui.memory(|m| m.has_focus(id));
                    let pill_w = col.min(440.0);
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                        .stroke(Stroke::new(
                            1.0,
                            if focused { p.border_strong } else { p.border },
                        ))
                        .inner_margin(Margin {
                            left: 10,
                            right: 4,
                            top: 2,
                            bottom: 2,
                        })
                        .show(ui, |ui| {
                            ui.set_width((pill_w - 14.0).max(200.0));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::new(14.0, 26.0), Sense::hover());
                                paint_icon(
                                    ui.painter(),
                                    ir.center(),
                                    "⌕",
                                    14.0,
                                    if focused { p.ink } else { p.text3 },
                                );
                                let status = match (f.query.trim().is_empty(), f.total) {
                                    (true, _) => String::new(),
                                    (false, 0) => "Nada encontrado".to_string(),
                                    (false, n) => format!("{} de {n}", f.current + 1),
                                };
                                let status_w = if status.is_empty() {
                                    0.0
                                } else {
                                    ui.painter()
                                        .layout_no_wrap(
                                            status.clone(),
                                            FontId::proportional(theme::FS_SMALL),
                                            Color32::PLACEHOLDER,
                                        )
                                        .size()
                                        .x
                                        + 8.0
                                };
                                let right_w = status_w + 3.0 * (theme::ICON_BUTTON + 4.0);
                                let field = ui.add(
                                    TextEdit::singleline(&mut f.query)
                                        .id(id)
                                        .frame(egui::Frame::NONE)
                                        .desired_width((ui.available_width() - right_w).max(80.0))
                                        .min_size(Vec2::new(0.0, 26.0))
                                        .hint_text(
                                            RichText::new("Buscar nesta conversa").color(p.text3),
                                        )
                                        .align(egui::Align2::LEFT_CENTER),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::SearchInput,
                                        true,
                                        "Buscar nesta conversa",
                                    )
                                });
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
                                let mut step = 0i32;
                                if field.lost_focus() && enter {
                                    step = if shift { -1 } else { 1 };
                                    field.request_focus();
                                }
                                if esc && (field.has_focus() || field.lost_focus()) {
                                    close = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    if icon_button(ui, "✕", "Fechar a busca (Esc)", &p).clicked()
                                    {
                                        close = true;
                                    }
                                    if icon_button(ui, "⌄", "Próximo (Enter)", &p).clicked() {
                                        step = 1;
                                    }
                                    if icon_button(ui, "⌃", "Anterior (⇧ Enter)", &p).clicked()
                                    {
                                        step = -1;
                                    }
                                    if !status.is_empty() {
                                        ui.add_space(theme::SPACE_XS);
                                        ui.label(
                                            RichText::new(status)
                                                .size(theme::FS_SMALL)
                                                .color(p.text3),
                                        );
                                    }
                                });
                                if step != 0 && f.total > 0 {
                                    f.current = (f.current as i32 + step).rem_euclid(f.total as i32)
                                        as usize;
                                    f.scroll = true;
                                }
                            });
                        });
                });
            });
        if close {
            self.tcache.find = None;
        }
    }

    /// Contexto quase cheio: avisa acima do campo e oferece resumir aqui (`/compact`) ou
    /// continuar numa sessão nova.
    pub(in crate::app) fn context_notice(&mut self, ui: &mut Ui, sid: u64) {
        let Some(s) = self.store.session(sid) else {
            return;
        };
        let (used, window) = s.context;
        let share = if window > 0 {
            used as f32 / window as f32
        } else {
            0.0
        };
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("contexto", sid)),
            share >= CONTEXT_WARN,
            MODAL_ANIM_S as f32,
        );
        if t <= 0.0 {
            return;
        }
        let can_compact = self.slim_session(sid).is_some();
        let running = self.busy(sid) || self.closing.contains_key(&sid);
        let p = self.theme.palette;
        let mut fresh = false;
        let mut compact_now = false;
        announce(
            ui,
            Id::unique(("aviso-contexto", sid)),
            "A conversa está perto do limite de contexto do modelo.",
        );
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            // Numa linha só: o ícone na mesma vertical dos avisos.
            dock_row(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(DOCK_ROW_H);
                    ui.spacing_mut().item_spacing.x = NOTICE_GAP;
                    ui.add_space(DOCK_ICON_X - NOTICE_ICON / 2.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(NOTICE_ICON), Sense::hover());
                    paint_icon(ui.painter(), r.center(), "alert", 15.0, p.warning);
                    // O texto começa junto do ícone e quebra em linhas antes dos botões: cortado,
                    // sumia justo o porquê do aviso.
                    let fresh_btn = Btn::new("Continuar em sessão nova", Kind::Secondary).small();
                    let compact_btn = Btn::new("Resumir", Kind::Soft).small();
                    let bw = fresh_btn.width(ui, &p)
                        + if can_compact { compact_btn.width(ui, &p) + ui.spacing().item_spacing.x } else { 0.0 };
                    let pct = (share * 100.0).round() as u32;
                    let text_w = (ui.available_width() - bw - NOTICE_GAP).max(0.0);
                    // Medido antes: o bloco inteiro entra na linha e fica centrado com o ícone e os botões.
                    let msg = format!("A conversa já usa {pct}% do contexto. Perto do limite, o agente esquece o começo.");
                    let g = ui.painter().layout(msg.clone(), FontId::proportional(theme::FS_SMALL), p.text2, text_w);
                    let (tr, tresp) = ui.allocate_exact_size(Vec2::new(text_w, g.size().y), Sense::hover());
                    tresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &msg));
                    ui.painter().galley(tr.left_top(), g, p.text2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        fresh = fresh_btn.show(ui, &p).on_hover_text("Abre uma sessão neste projeto com os últimos turnos desta conversa para você revisar e mandar").clicked();
                        if can_compact {
                            compact_now = compact_btn.show(ui, &p).on_hover_text("Roda /compact: resume o histórico preservando esta mesma sessão e decisões antigas").clicked();
                        }
                    });
                });
            });
        });
        if fresh {
            self.continue_in_new_session(sid);
        } else if compact_now {
            if running {
                self.command_while_running(sid, COMPACT_COMMAND);
            } else {
                self.compact(sid, COMPACT_COMMAND.to_string(), String::new());
            }
        }
    }

    /// Faixa contextual ao cruzar a fronteira `Code Mode ↔ Acesso total` numa conversa com histórico
    /// de ferramentas ou jobs ativos: oferece abrir uma conversa limpa com o contexto herdado.
    pub(in crate::app) fn mode_transition_notice(&mut self, ui: &mut Ui, sid: u64) {
        let hint = self.mode_hints.get(&sid).copied();
        let t = ui.ctx().animate_bool_with_time(
            Id::unique(("aviso-modo", sid)),
            hint.is_some(),
            MODAL_ANIM_S as f32,
        );
        if t <= 0.0 {
            return;
        }
        let Some(hint) = hint else { return };
        let p = self.theme.palette;
        let jobs = self.session_jobs(sid);
        let to_code = hint.to == Autonomy::Code;
        let has_job_risk = to_code && jobs > 0;
        let (bar_c, glyph, glyph_c, msg, cta) = if has_job_risk {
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
        let mut open_fresh = false;
        let mut dismiss = false;
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            let r = dock_row(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(DOCK_ROW_H);
                    ui.spacing_mut().item_spacing.x = NOTICE_GAP;
                    ui.add_space(DOCK_ICON_X - NOTICE_ICON / 2.0);
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(NOTICE_ICON), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), glyph, 14.0, glyph_c);
                    let btn = Btn::new(cta, Kind::Secondary).small();
                    let bw = btn.width(ui, &p) + 28.0;
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - bw - NOTICE_GAP).max(40.0));
                        ui.add(egui::Label::new(RichText::new(&msg).size(theme::FS_SMALL).color(p.text2)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if icon_button(ui, "✕", "Continuar nesta conversa", &p).clicked() {
                            dismiss = true;
                        }
                        if btn.show(ui, &p).on_hover_text("Abre uma sessão nova já neste modo com o resumo e os arquivos desta conversa anexados").clicked() {
                            open_fresh = true;
                        }
                    });
                });
            })
                .response
                .rect;
            let bar = egui::Rect::from_min_max(egui::pos2(r.left() + 1.0, r.top() + 5.0), egui::pos2(r.left() + 3.5, r.bottom() - 5.0));
            ui.painter().rect_filled(bar, CornerRadius::same(theme::RADIUS_XXS), bar_c.gamma_multiply(0.75));
        });
        if dismiss {
            self.mode_hints.remove(&sid);
        }
        if open_fresh {
            // Reverte a sessão antiga para o modo em que ela já estava trabalhando (preserva o cache dela)
            // e abre a sessão nova já no modo alvo com contexto herdado limpo.
            let target = hint.to;
            let restore = hint.from;
            self.mode_hints.remove(&sid);
            self.pending_mode_marker.remove(&sid);
            if let Some(s) = self.store.session_mut(sid) {
                s.autonomy_override = Some(restore);
            }
            self.sync_session_engine_mode(sid);
            self.continue_in_new_session_in_mode(sid, Some(target));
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
        self.handoffs.insert(new, bundle);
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
        // O mesmo cache dos passos da conversa: a entrada só é lida de novo quando muda.
        let facts = match self.tool_facts.get(&(sid, idx)) {
            Some(f) if f.key == (name.len(), input.len()) => f.clone(),
            _ => {
                let (name, input) = (name.clone(), input.clone());
                self.facts(sid, idx, &name, &input)
            }
        };
        facts.todos.clone()
    }

    /// Plano, fila, subagentes e comandos em segundo plano numa linha só de chips: cada chip resume
    /// a sua peça, e um clique abre o resto dela embaixo da linha (uma de cada vez).
    pub(in crate::app) fn work_strip(&mut self, ui: &mut Ui, sid: u64) {
        // Fila que você parou: já vem aberta, porque é nela que está o "Enviar".
        let held = self.queue_held.contains(&sid).then_some(TrayPart::Queue);
        let open = self.tray_open.get(&sid).copied().unwrap_or(held);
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
            MODAL_ANIM_S as f32,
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
        match open {
            Some(TrayPart::Plan) => {
                if let Some((_, items)) = &plan {
                    dock_body(ui, |ui| plan_body(ui, &p, sid, items));
                }
            }
            Some(TrayPart::Queue) if queue.is_some() => self.queue_body(ui, sid),
            Some(TrayPart::Subagents) => {
                if let Some((_, visible)) = &subs {
                    dock_body(ui, |ui| self.subagents_body(ui, sid, visible));
                }
            }
            Some(TrayPart::Jobs) => {
                if let Some((_, part)) = &jobs {
                    dock_body(ui, |ui| self.jobs_body(ui, sid, part));
                }
            }
            _ => {}
        }
        match (pick, &subs, &jobs) {
            (Some((part, ChipPick::Toggle)), ..) => {
                self.tray_open
                    .insert(sid, (open != Some(part)).then_some(part));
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

    /// Plano do agente enquanto ele trabalha: a tarefa atual e quantas já foram feitas; aberto, a
    /// lista inteira. Some quando o agente para ou termina tudo.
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
        // A tarefa em andamento; sem uma marcada (o Codex só diz feita ou não), a primeira que falta.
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
            // Aberto, a lista já destaca a tarefa atual: o chip só diz o que é.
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

    /// Mensagens na fila: o que vai quando o agente terminar.
    pub(in crate::app) fn queue_chip(&self, sid: u64) -> Option<TrayChip> {
        let items = self.queued.get(&sid)?;
        let head = items.first()?;
        let label = match (self.queue_held.contains(&sid), items.len()) {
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

    /// A fila aberta: a primeira mensagem, com Editar e Cancelar. "Enviar agora" só para texto sem
    /// anexo (o Slim só anexa no começo de uma resposta). Depois de "Parar", a fila espera:
    /// "Enviar" a libera.
    pub(in crate::app) fn queue_body(&mut self, ui: &mut Ui, sid: u64) {
        let Some(items) = self.queued.get(&sid).cloned() else {
            return;
        };
        let Some(head) = items.first().cloned() else {
            return;
        };
        let text = items.join("\n\n");
        let p = self.theme.palette;
        let (mut edit, mut cancel, mut now, mut release) = (false, false, false, false);
        let live = self.runs.contains_key(&sid);
        let held = self.queue_held.contains(&sid);
        // Com anexo, a primeira da fila só vai no começo de uma resposta (ver `steer`); conferido
        // uma vez por texto, não a cada quadro.
        let attached = match &self.comp.head_attached {
            Some((s, t, a)) if *s == sid && *t == head => *a,
            _ => {
                let a = self.carries_attachments(sid, &head);
                self.comp.head_attached = Some((sid, head.clone(), a));
                a
            }
        };
        dock_body(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(DOCK_ROW_H);
                ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                ui.add_space(DOCK_TEXT_X);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    cancel = Btn::new("Cancelar", Kind::Ghost).small().show(ui, &p).on_hover_text("Tira a mensagem da fila").clicked();
                    edit = Btn::new("Editar", Kind::Ghost).small().show(ui, &p).on_hover_text("Volta a mensagem para o campo").clicked();
                    if held {
                        release = Btn::new("Enviar", Kind::Ghost).small().show(ui, &p).on_hover_text("Você parou o agente: a fila espera você. Manda a fila quando ele estiver livre").clicked();
                    } else if live && !is_command(&head) && !attached {
                        now = Btn::new("Enviar agora", Kind::Ghost).small().show(ui, &p).on_hover_text("Manda já para o agente, que lê na próxima pausa entre passos (⌥ Enter)").clicked();
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let first = head.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                        ui.add(egui::Label::new(RichText::new(first).size(theme::FS_SMALL).color(p.text2)).truncate()).on_hover_text(&text);
                    });
                });
            });
        });
        if edit || cancel {
            self.queued.remove(&sid);
            self.queue_held.remove(&sid);
        }
        if release {
            self.queue_held.remove(&sid);
        }
        if now {
            // Só a primeira vai já; o resto continua na fila.
            self.queued.remove(&sid);
            let rest: Vec<String> = items[1..].to_vec();
            if !rest.is_empty() {
                self.queued.insert(sid, rest);
            }
            // O botão só aparece para texto (um comando nunca vai como mensagem). Se a execução
            // já não aceita, a mensagem volta para a frente da fila, na mesma ordem.
            if !self.runs.get(&sid).is_some_and(|h| h.steer(head.clone())) {
                self.queue_front(sid, vec![head]);
            }
        }
        if edit {
            // Junta com o que já estiver escrito no campo, sem perder nada.
            self.composer = if self.composer.trim().is_empty() {
                text
            } else {
                format!("{text}\n\n{}", self.composer)
            };
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
    }

    /// Lado direito da barra do campo (o layout é da direita para a esquerda): enviar, 8 px,
    /// modelo, 4 px, modo. Devolve se o enviar foi clicado.
    pub(in crate::app) fn composer_controls(
        &mut self,
        ui: &mut Ui,
        sid: Option<u64>,
        running: bool,
        pid: Option<u64>,
    ) -> bool {
        let send = self.send_or_stop(ui, sid, running);
        ui.add_space(theme::SPACE_S);
        if let Some(pid) = pid {
            self.model_chip(ui, pid);
            self.mode_chip(ui, sid, pid);
        }
        send
    }

    /// O painel do Finder abre na hora e sem travar o app: criado aqui (na thread da interface)
    /// ele já começa a abrir, e a espera pela escolha fica noutra thread, como no campo de pasta.
    pub(in crate::app) fn attach_button(&mut self, ui: &mut Ui, pid: Option<u64>) {
        let p = self.theme.palette;
        if let Some((for_pid, choice)) = self.dlg.attach_pick.poll()
            && let Some(files) = choice.filter(|f| !f.is_empty())
        {
            self.attach_paths(for_pid, files);
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
        if control_button(ui, "＋", "Anexar arquivos (ou arraste para a janela)", &p).clicked()
            && !self.dlg.attach_pick.is_busy()
            && let Some(pid) = pid
            && let Some(dir) = self.store.project(pid).map(|pr| pr.path.clone())
        {
            let choice = rfd::AsyncFileDialog::new().set_directory(&dir).pick_files();
            self.dlg.attach_pick.spawn(ui.ctx(), move || {
                (
                    pid,
                    crate::util::block_on(choice)
                        .map(|hs| hs.into_iter().map(|h| h.path().to_path_buf()).collect()),
                )
            });
        }
    }

    /// Botão redondo: enviar (seta) ou parar (quadrado) quando o agente está trabalhando.
    pub(in crate::app) fn send_or_stop(
        &mut self,
        ui: &mut Ui,
        sid: Option<u64>,
        running: bool,
    ) -> bool {
        let p = self.theme.palette;
        if running {
            let stopping = sid.is_some_and(|s| self.stopping.contains(&s));
            let tip = if stopping {
                "Parando o agente…"
            } else {
                "Parar o agente"
            };
            if round_button(ui, "■", tip, &p, !stopping).clicked()
                && !stopping
                && let Some(s) = sid
            {
                self.stop(s);
            }
            false
        } else {
            let has_handoff = sid.is_some_and(|s| self.handoffs.contains_key(&s));
            let enabled = !self.composer.trim().is_empty()
                || !self.comp.attachments.is_empty()
                || has_handoff;
            let tip = if has_handoff && self.composer.trim().is_empty() {
                "Enviar com o contexto herdado (Enter)"
            } else if enabled {
                "Enviar (Enter)"
            } else {
                "Escreva uma mensagem para enviar"
            };
            round_button(ui, "↑", tip, &p, enabled).clicked() && enabled
        }
    }

    /// Menu de um chip do campo de mensagem: alinha a borda direita diretamente ao próprio chip
    /// (com a altura vertical do campo para respirar fora da moldura), abrindo acima ou abaixo.
    pub(in crate::app) fn composer_popup<'a>(&self, resp: &egui::Response) -> egui::Popup<'a> {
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

    /// Opacidade suave de entrada (0 → 1 em 120 ms) para os popups do composer ao abrir.
    pub(in crate::app) fn popup_fade(&self, ui: &Ui, id: Id) -> f32 {
        if self.store.settings.reduce_motion {
            return 1.0;
        }
        let now = ui.input(|i| i.time);
        let since = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
        anim_progress(ui.ctx(), since, 0.12)
    }

    /// Chip do modo: vale só para esta conversa (ou como padrão do projeto na tela de nova sessão).
    /// Com o swarm ligado o chip mostra "Swarm"; em Code Mode ganha uma superfície discreta.
    pub(in crate::app) fn mode_chip(&mut self, ui: &mut Ui, sid: Option<u64>, pid: u64) {
        let p = self.theme.palette;
        let Some((kind, proj_default)) = self
            .store
            .project(pid)
            .map(|pr| (pr.agent, pr.autonomy.shown_for(pr.agent)))
        else {
            return;
        };
        let current = self.effective_autonomy(sid, pid);
        let offer = self.swarm_offer(sid);
        let swarm_on = offer.is_some() && swarm::swarm_task(&self.composer).is_some();
        let (label, (glyph, color), tip) = if swarm_on {
            (
                "Swarm",
                ("◇", p.text2),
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
                mode_icon(current, &p),
                format!("{}\n{scope} · ⇧ Tab troca o modo", current.hint()),
            )
        };
        // Em Code Mode, o chip ganha destaque discreto (superfície suave nos dois temas) para orientação imediata.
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
        let resp = chip.show(ui, &p).on_hover_text(tip);
        // Micro-pulso sutil no chip ao trocar de modo (por ⇧Tab ou menu) para confirmar a troca.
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
            // A hora vem antes: `input` dentro de `data_mut` pega a mesma trava do contexto (trava o app).
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| d.insert_temp(fade_id, now));
        }
        let mut swarm_clicked = false;
        let mut picked_mode: Option<Autonomy> = None;
        let mut make_default = false;
        self.composer_popup(&resp).show(|ui| {
            ui.set_width(theme::MENU_WIDTH - 2.0 * theme::MENU_MARGIN as f32);
            ui.multiply_opacity(self.popup_fade(ui, fade_id));
            ui.spacing_mut().item_spacing.y = 2.0;
            let scope_hdr = if sid.is_some() {
                "Modo desta conversa"
            } else {
                "Padrão de novas conversas"
            };
            ui.horizontal(|ui| {
                ui.add_space(MENU_PAD);
                ui.label(
                    RichText::new(scope_hdr)
                        .size(theme::FS_CAPTION)
                        .color(p.text3),
                );
            });
            ui.add_space(theme::SPACE_XXS);
            for &a in kind.autonomy_choices() {
                if pick_row(
                    ui,
                    &p,
                    Some(mode_icon(a, &p)),
                    a.short(),
                    a.hint(),
                    current == a,
                )
                .clicked()
                {
                    picked_mode = Some(a);
                }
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
            // O swarm não é um nível de permissão: fica num bloco à parte e liga/desliga.
            if let Some(here) = offer {
                ui.add_space(theme::SPACE_XXS);
                menu_rule(ui, &p);
                ui.add_space(theme::SPACE_XXS);
                // Como as dos modos, cabe numa linha do menu (ver `mode_hints_fit_the_menu`).
                let desc = if here { SWARM_HERE } else { SWARM_NEW };
                swarm_clicked =
                    pick_row(ui, &p, Some(("◇", p.text2)), "Swarm", desc, swarm_on).clicked();
            }
            ui.add_space(theme::SPACE_XXS);
            menu_rule(ui, &p);
            let footer_text = if sid.is_some() {
                "trocar modo"
            } else {
                "trocar padrão"
            };
            menu_footer(ui, |ui| key_hint(ui, "⇧ Tab", footer_text, &p));
        });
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

    /// Provedor do Slim de onde vem o modelo do projeto: o escolhido junto com o modelo ou, sem
    /// escolha, o que está em uso no Slim.
    pub(in crate::app) fn project_provider(
        &self,
        proj: &store::Project,
    ) -> Option<slim_tui::api::LoginProvider> {
        crate::accounts::by_key(&proj.provider).or(self.accounts.active)
    }

    /// O modelo de fato do projeto no Slim: o escolhido ou, sem escolha, o padrão do provedor em
    /// uso (só ele é conhecido; o padrão de outro provedor fica sem nome).
    pub(in crate::app) fn project_model_id<'a>(
        &'a self,
        proj: &'a store::Project,
        provider: Option<slim_tui::api::LoginProvider>,
    ) -> &'a str {
        let id = proj.model.trim();
        if id.is_empty() && provider == self.accounts.active {
            self.accounts.default_model.as_deref().unwrap_or("")
        } else {
            id
        }
    }

    /// O que vem depois do nome do agente no chip: o modelo escolhido (o nome legível, quando o
    /// catálogo tem) ou, sem modelo conhecido, o nome do provedor.
    pub(in crate::app) fn model_detail(&self, proj: &store::Project) -> String {
        let id = proj.model.trim();
        if proj.agent.is_native() {
            let provider = self.project_provider(proj);
            let id = self.project_model_id(proj, provider);
            if id.is_empty() {
                return provider
                    .map(|a| crate::accounts::meta(a).name.to_string())
                    .unwrap_or_default();
            }
            return elide_chars(
                &self
                    .slim_model_name(provider, id)
                    .unwrap_or_else(|| id.to_string()),
                40,
            );
        }
        elide_chars(id, 40)
    }

    /// O modelo que vai responder na sessão, pelo nome legível: o do agente de swarm, o do
    /// projeto ou, sem escolha, o padrão do provedor (ou só o nome do provedor).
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
            Some(m) => elide_chars(
                &self
                    .slim_model_name(self.project_provider(pr), m)
                    .unwrap_or_else(|| m.to_string()),
                40,
            ),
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

    /// Níveis de esforço que o modelo `id` do provedor aceita: os do catálogo (nenhum quando o
    /// modelo não tem esse ajuste, como o Haiku). Fora do catálogo: os da geração, se for um
    /// Claude na Anthropic; senão todos os do agente (o nome foi digitado, a escolha é da pessoa).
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

    /// O esforço que vale quando a pessoa escolhe "Padrão" no menu. Só a Anthropic documenta o
    /// padrão por geração; nos outros provedores a escolha continua sem rótulo.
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

    /// O esforço que vai para o Slim: o do projeto, se o modelo da execução aceita; senão o padrão
    /// do modelo. Assim um "Ultra" escolhido para um GPT não quebra a execução depois de trocar
    /// para um Claude (a escolha continua guardada e volta a valer no modelo que aceita).
    pub(in crate::app) fn run_effort(&self, project: &store::Project, model: &str) -> String {
        let provider = self.project_provider(project);
        let id = if model.trim().is_empty() && provider == self.accounts.active {
            self.accounts.default_model.as_deref().unwrap_or("")
        } else {
            model.trim()
        };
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

    /// Chip do modelo: um painel com a busca e os modelos dos provedores conectados, agrupados por
    /// provedor, e o esforço de raciocínio. Mostra só o modelo: o motor é sempre o Slim, e os
    /// provedores só fornecem os modelos.
    pub(in crate::app) fn model_chip(&mut self, ui: &mut Ui, pid: u64) {
        let p = self.theme.palette;
        let Some(proj) = self.store.project(pid).cloned() else {
            return;
        };
        let detail = self.model_detail(&proj);
        let levels = self.effort_levels(&proj);
        let effort = levels.iter().position(|l| *l == proj.effort.trim());
        let label = if detail.is_empty() {
            "Modelo padrão"
        } else {
            detail.as_str()
        };
        let model_tip = if proj.model.trim().is_empty() && !detail.is_empty() {
            format!("Modelo padrão ({detail})")
        } else {
            label.to_string()
        };
        let tip = match effort {
            Some(i) => format!(
                "{model_tip}\nEsforço: {}",
                AgentKind::effort_label(levels[i])
            ),
            None => model_tip,
        };
        let mut chip = Btn::new(label, Kind::Ghost)
            .small()
            .height(theme::CONTROL_H)
            .chevron();
        if let Some(i) = effort {
            chip = chip.bars(i + 1, levels.len());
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
                && self.accounts.is_connected(slim_tui::api::LoginProvider::Devin)
            {
                self.accounts.refresh_models(slim_tui::api::LoginProvider::Devin);
            }
            self.model_menu.open = self.project_provider(&proj);
            // A hora vem antes: `input` dentro de `data_mut` pega a mesma trava do contexto (trava o app).
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| {
                d.insert_temp(fade_id, now);
                // Evita a pastilha do esforço ou da aba de provedor deslizar de um estado antigo ao abrir.
                let eff_id = Id::unique("esforco");
                d.remove_temp::<(f32, f32, f64)>(eff_id.with("l"));
                d.remove_temp::<(f32, f32, f64)>(eff_id.with("w"));
                let tab_id = Id::unique("provedor-aba");
                d.remove_temp::<(f32, f32, f64)>(tab_id.with("l"));
                d.remove_temp::<(f32, f32, f64)>(tab_id.with("w"));
            });
        }
        self.composer_popup(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(theme::MENU_WIDTH - 2.0 * theme::MENU_MARGIN as f32);
            ui.multiply_opacity(self.popup_fade(ui, fade_id));
            ui.spacing_mut().item_spacing.y = 2.0;
            // Teclado: ↑/↓ andam pela lista sem sair da busca, ←/→ trocam o provedor (busca vazia), Enter escolhe, Esc fecha.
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
            let field = menu_search(ui, &p, &mut self.model_menu.query, "Buscar ou digitar um modelo");
            if just_opened {
                field.request_focus();
            }
            menu_rule(ui, &p);
            ui.add_space(theme::SPACE_XS);
            let typed = self.model_menu.query.trim().to_string();
            let q = typed.to_lowercase();
            if typed != self.model_menu.query_seen {
                // Buscando, o primeiro resultado já fica com o destaque: Enter escolhe ele.
                self.model_menu.query_seen = typed.clone();
                self.model_menu.nav.cursor = (!q.is_empty()).then_some(0);
            }
            self.model_menu.nav.begin(up, down, enter);
            // (provedor do Slim a ativar, id do modelo)
            let mut pick: Option<(Option<slim_tui::api::LoginProvider>, String)> = None;
            let mut exact = false;
            let mut found = false;
            let current = proj.agent.is_native().then(|| (self.project_provider(&proj), proj.model.as_str()));
            if q.is_empty() {
                self.slim_provider_tabs(ui, left, right);
            }
            let list = egui::ScrollArea::vertical().id_salt("modelos").max_height(MODEL_LIST_H).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if let Some(got) = self.slim_model_list(ui, &q, current, &mut exact, &mut found) {
                    pick = Some(got);
                }
                if !q.is_empty() && !exact {
                    if !found {
                        ui.horizontal(|ui| {
                            ui.set_height(30.0);
                            ui.add_space(MENU_PAD);
                            ui.label(RichText::new(format!("Nenhum modelo com “{}”.", elide_chars(&typed, 32))).size(theme::FS_SMALL).color(p.text2));
                        });
                    }
                    let title = format!("Usar “{}”", elide_chars(&typed, 36));
                    let desc = if found { "Usa o nome digitado" } else { "Enter usa esse nome mesmo assim" };
                    let row = MenuRow { lead: Some(("›", p.text2)), title: &title, desc, ..MenuRow::default() };
                    if nav_row(ui, &p, &mut self.model_menu.nav, row).0 {
                        pick = Some((None, typed.clone()));
                    }
                }
            });
            scroll_fades(ui, &list, p.menu);
            ui.add_space(theme::SPACE_XS);
            // Esforço de raciocínio do modelo do projeto.
            let levels = self.effort_levels(&proj);
            let default = self.default_effort(&proj);
            if !levels.is_empty() {
                menu_rule(ui, &p);
                ui.add_space(theme::SPACE_M);
                let at = levels.iter().position(|l| *l == proj.effort.trim()).map_or(0, |i| i + 1);
                let selected = if at == 0 { None } else { levels.get(at - 1).copied() };
                let position = |level: &str| levels.iter().position(|l| *l == level);
                let (hint, hint_color) = match (selected, default) {
                    (Some(selected), Some(default)) if position(selected) > position(default) => (
                        format!("Acima do padrão ({}): mais lento", AgentKind::effort_label(default)),
                        p.warning,
                    ),
                    (Some(selected), Some(default)) if position(selected) < position(default) => (
                        format!("Abaixo do padrão ({}): mais rápido", AgentKind::effort_label(default)),
                        p.text3,
                    ),
                    (Some(selected), Some(default)) if position(selected) == position(default) => (
                        "Padrão do modelo".to_string(),
                        p.text3,
                    ),
                    (None, Some(default)) => (
                        format!("Padrão: {}", AgentKind::effort_label(default)),
                        p.text3,
                    ),
                    _ => ("Mais esforço, respostas mais lentas".to_string(), p.text3),
                };
                ui.horizontal(|ui| {
                    ui.add_space(MENU_PAD);
                    ui.label(RichText::new("Esforço de raciocínio").size(theme::FS_SMALL).color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(MENU_PAD);
                        ui.label(RichText::new(hint).size(theme::FS_CAPTION).color(hint_color));
                    });
                });
                ui.add_space(theme::SPACE_XS);
                // Com 4+ níveis, "Padrão" sem parênteses dá respiro confortável a todos os segmentos.
                let default_label = if levels.len() >= 4 {
                    None
                } else {
                    default.map(|d| format!("Padrão ({})", AgentKind::effort_label(d)))
                };
                let default_label = default_label.as_deref().unwrap_or("Padrão");
                let mut labels = vec![default_label];
                labels.extend(levels.iter().map(|l| AgentKind::effort_label(l)));
                if let Some(i) = fit_segmented(ui, &p, Id::unique("esforco"), &labels, at, 0.0, |_, _, _, _| {}) {
                    if let Some(pr) = self.store.project_mut(pid) {
                        pr.effort = if i == 0 { String::new() } else { levels[i - 1].to_string() };
                    }
                    self.mark_dirty();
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
                // O provedor do Slim vale para tudo (até o Slim no terminal): trocar avisa e dá para desfazer.
                let was = self.accounts.active;
                let before = (proj.agent, proj.model.clone(), proj.provider.clone(), proj.effort.clone());
                let mut switched = None;
                if let Some(pr) = provider.filter(|pr| self.accounts.active != Some(*pr)) {
                    self.accounts.use_provider(pr);
                    if self.accounts.active != Some(pr) {
                        self.toast_error(format!("Não consegui usar {}.", crate::accounts::meta(pr).name));
                        return;
                    }
                    switched = Some(pr);
                }
                // O esforço do projeto era do modelo antigo: no novo, só fica se ele aceita e não
                // passa do padrão dele (senão um "Alto" de um GPT vira overthinking num Opus 5.5).
                // Recolher o mesmo modelo não mexe na escolha já feita.
                let new_provider = provider.or_else(|| self.project_provider(&proj));
                let new_levels = self.effort_levels_for(AgentKind::Slim, new_provider, &id);
                let new_default = self.default_effort_for(new_provider, &id);
                let same_model = proj.model.trim() == id
                    && provider.is_none_or(|prov| proj.provider == crate::accounts::meta(prov).store_key);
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
                    // Nome digitado ("Usar …") fica no provedor que o projeto já usava.
                    if let Some(prov) = provider {
                        pr.provider = crate::accounts::meta(prov).store_key.to_string();
                    }
                }
                let mut overflow_note: Option<String> = None;
                if let Some(new_window) = model_context_window(new_provider, &id)
                    && let Some(sid) = self.store.selected_session
                    && let Some(sess) = self.store.session_mut(sid)
                    && sess.project_id == pid
                    && sess.context.0 > 0
                {
                    sess.context.1 = new_window;
                    if sess.context.0 > new_window {
                        overflow_note = Some(format!(
                            "O contexto atual (~{}k) excede a janela deste modelo ({}k): o Slim vai compactar em partes antes de enviar.",
                            sess.context.0.div_ceil(1000),
                            new_window / 1000
                        ));
                    }
                }
                if let Some(now) = switched {
                    let (agent, model, provider, effort) = before;
                    let undo = ToastAction::RestoreModel { pid, agent, model, provider, effort, active: was };
                    let mut message = format!("O Slim passou a usar {}, também no terminal.", crate::accounts::meta(now).name);
                    if effort_reset {
                        message.push(' ');
                        message.push_str(&effort_reset_note(new_default));
                    }
                    if let Some(note) = overflow_note {
                        message.push(' ');
                        message.push_str(&note);
                    }
                    self.toast_with(message, ToastIcon::Info, Some(("Desfazer", undo)));
                } else if effort_reset || overflow_note.is_some() {
                    let mut parts = Vec::new();
                    if effort_reset {
                        parts.push(effort_reset_note(new_default));
                    }
                    if let Some(note) = overflow_note {
                        parts.push(note);
                    }
                    self.toast_with(parts.join(" "), ToastIcon::Info, None);
                }
                self.mark_dirty();
                ui.close();
            }
        });
    }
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

/// Mensagens (da pessoa, do agente e linhas de status) que contêm o texto, sem diferenciar
/// maiúsculas, em ordem.
pub(in crate::app) fn find_hits(msgs: &[Msg], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    msgs.iter()
        .enumerate()
        .filter(|(_, m)| match m {
            Msg::User { text, .. } | Msg::Assistant { text } | Msg::Status { text, .. } => {
                text.to_lowercase().contains(&q)
            }
            _ => false,
        })
        .map(|(i, _)| i)
        .collect()
}

/// Porcentagens do contexto ocupado em que a cor muda para aviso e para perigo. Valem para o
/// número arredondado que a pessoa lê, no anel do cabeçalho e na barra da aba Contexto.
pub(in crate::app) const CONTEXT_WARN_PCT: u32 = 80;
pub(in crate::app) const CONTEXT_DANGER_PCT: u32 = 95;
/// A partir de que parte do contexto ocupada o app avisa acima do campo.
pub(in crate::app) const CONTEXT_WARN: f32 = CONTEXT_WARN_PCT as f32 / 100.0;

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
/// Tamanho máximo da conversa levada para a sessão nova (o fim fica; o começo é cortado).
pub(in crate::app) const HANDOFF_MAX: usize = 12_000;

/// Texto para começar a sessão nova: o título da anterior e a conversa em Markdown, com o
/// começo cortado se passar de `HANDOFF_MAX`.
#[cfg(test)]
pub(in crate::app) fn handoff_text(s: &store::Session) -> String {
    let b = handoff_bundle(s);
    compose_handoff_prompt(&b, "Siga de onde paramos.")
}

/// Coleta até 8 arquivos mais relevantes da sessão (editados primeiro, depois lidos) para o handoff.
pub(in crate::app) fn handoff_files(s: &store::Session) -> Vec<(String, bool)> {
    let mut edited: Vec<String> = Vec::new();
    let mut read: Vec<String> = Vec::new();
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

/// Monta o pacote estruturado de contexto herdado para abrir uma conversa limpa em outro modo.
/// Quando a sessão Slim já possui `SpeculativeCompaction` ou `Compaction` persistido, usa o
/// resumo semântico + uma cauda curta recente em vez de despejar 12 KB de Markdown bruto.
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
        let tail = if md.len() > HANDOFF_TAIL_WITH_CHECKPOINT {
            crate::text_util::tail_bytes(&md, HANDOFF_TAIL_WITH_CHECKPOINT, "…")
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
