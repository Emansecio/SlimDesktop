use super::*;

impl App {
    pub(super) fn swarm_graph(
        &mut self,
        ui: &mut Ui,
        e: &Engine,
        states: &HashMap<String, State>,
        acts: &mut Vec<Act>,
    ) {
        let p = self.theme.palette;
        let (id, head) = (e.id().to_string(), e.roster.head);
        let st = &mut self.swarm.ui;
        if st
            .points
            .as_ref()
            .is_none_or(|(s, h, _)| *s != id || *h != head)
        {
            st.points = Some((id.clone(), head, view::replay_points(&e.entries).into()));
            if st
                .replay
                .as_ref()
                .is_some_and(|r| st.points.as_ref().is_some_and(|x| r.i >= x.2.len()))
            {
                st.replay = None;
            }
        }
        let points: Rc<[u64]> = st
            .points
            .as_ref()
            .map(|x| x.2.clone())
            .unwrap_or_else(|| Rc::from(Vec::new()));
        let len = points.len();
        if len == 0 {
            st.replay = None;
        }
        let (now, uniform, speed) = (ui.input(|i| i.time), st.uniform, st.speed);
        let delay_s =
            |i| view::replay_delay_ms(&e.entries, &points, i, uniform, speed) as f64 / 1000.0;
        if let Some(r) = &mut st.replay
            && r.playing
        {
            if now >= r.due {
                if r.i + 1 < len {
                    r.i += 1;
                    r.due = now + delay_s(r.i);
                }
                if r.i + 1 >= len {
                    r.playing = false;
                }
            }
            if r.playing {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64((r.due - now).max(0.016)));
            }
        }
        let cur = st.replay.as_ref().map_or(len.saturating_sub(1), |r| r.i);
        let playing = st.replay.as_ref().is_some_and(|r| r.playing);
        let live = st.replay.is_none();
        let mut go: Option<Option<Replay>> = None;
        let paused_at = |i| {
            Some(Some(Replay {
                i,
                playing: false,
                due: 0.0,
            }))
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let any = len > 1;
            for (kind, tip, on, dest) in [
                (
                    Transport::Start,
                    "Voltar ao primeiro post",
                    any && cur > 0,
                    0,
                ),
                (
                    Transport::Prev,
                    "Post anterior",
                    any && cur > 0,
                    cur.saturating_sub(1),
                ),
            ] {
                if transport(ui, &p, kind, tip, on).clicked() {
                    go = paused_at(dest);
                }
            }
            if playing {
                if transport(ui, &p, Transport::Pause, "Pausar", true).clicked() {
                    go = paused_at(cur);
                }
            } else if transport(ui, &p, Transport::Play, "Tocar a conversa desde aqui", any)
                .clicked()
            {
                let i = if cur + 1 >= len { 0 } else { cur };
                go = Some(Some(Replay {
                    i,
                    playing: true,
                    due: now + delay_s(i),
                }));
            }
            if transport(
                ui,
                &p,
                Transport::Next,
                "Próximo post",
                any && cur + 1 < len,
            )
            .clicked()
            {
                go = paused_at((cur + 1).min(len - 1));
            }
            ui.add_space(theme::SPACE_S);
            let mut v = cur;
            ui.spacing_mut().slider_width =
                (ui.available_width() - (74.0 + theme::ICON_BUTTON + 16.0)).max(60.0);
            let slider = ui.add_enabled(
                any,
                egui::Slider::new(&mut v, 0..=len.saturating_sub(1)).show_value(false),
            );
            slider
                .widget_info(|| WidgetInfo::labeled(egui::Role::Slider, any, "Posição no replay"));
            if slider.changed() && v != cur {
                go = paused_at(v);
            }
            ui.add_space(theme::SPACE_S);
            if filter_chip(ui, "Ao vivo", live, &p)
                .on_hover_text("Mostrar o quadro como está agora")
                .clicked()
            {
                go = Some(None);
            }
            let opts = icon_button(ui, "⚌", "Opções do grafo", &p);
            popup_menu(&opts, ACTION_MENU_W, |ui| {
                menu_toggle(ui, &p, "Esconder quem não participou", &mut st.hide_idle);
                menu_toggle(ui, &p, "Desenhar as chamadas por @all", &mut st.draw_all);
                let mut real_pace = !st.uniform;
                menu_toggle(ui, &p, "Replay no ritmo real dos posts", &mut real_pace);
                st.uniform = !real_pace;
                menu_rule(ui, &p);
                for (speed, label) in SPEEDS {
                    if menu_choice(
                        ui,
                        &p,
                        &format!("Velocidade {label}"),
                        "",
                        st.speed == speed,
                    ) {
                        st.speed = speed;
                    }
                }
            });
        });
        if let Some(r) = go {
            st.replay = r.filter(|r| r.playing || r.i + 1 < len);
        }
        let cur = st.replay.as_ref().map_or(len.saturating_sub(1), |r| r.i);
        let upto = if st.replay.is_some() {
            points.get(cur).copied().unwrap_or(0)
        } else {
            u64::MAX
        };
        if st
            .graph
            .as_ref()
            .is_none_or(|(s, h, u, _)| *s != id || *h != head || *u != upto)
        {
            st.graph = Some((
                id.clone(),
                head,
                upto,
                Rc::new(view::graph(&e.entries, &e.roster, upto)),
            ));
        }
        let Some(g) = st.graph.as_ref().map(|x| x.3.clone()) else {
            return;
        };
        let (hide_idle, draw_all) = (st.hide_idle, st.draw_all);
        let author = st
            .replay
            .as_ref()
            .and_then(|_| points.get(cur))
            .and_then(|n| e.entries.binary_search_by_key(n, |x| x.n).ok())
            .map(|i| e.entries[i].from.clone());
        let caption = match (&st.replay, g.posts) {
            (_, 0) => "Nenhum post ainda".into(),
            (Some(_), _) => format!(
                "Post {} de {len} (#{}), {} de conversa",
                cur + 1,
                points.get(cur).copied().unwrap_or(0),
                view::span_text(g.span_ms)
            ),
            (None, n) => format!(
                "{} em {}",
                plural(n, "post", "posts"),
                view::span_text(g.span_ms)
            ),
        };
        ui.add_space(theme::SPACE_XXS);
        ui.horizontal(|ui| {
            ui.label(tabular(ui, &caption, theme::FS_SMALL, p.text3));
            if live
                && let Some(m) = e
                    .roster
                    .active()
                    .find(|m| states.get(&m.spec.name) == Some(&State::Working))
            {
                let info = self.swarm_live_info(m.spec.session_id);
                let act = info.headline.as_deref().unwrap_or("trabalhando");
                let label = info.elapsed.as_ref().map_or_else(
                    || format!("· @{} ({act})", m.spec.name),
                    |el| format!("· @{} ({act}, {el})", m.spec.name),
                );
                let resp = ui.add(
                    Label::new(RichText::new(label).size(theme::FS_SMALL).color(p.text2))
                        .sense(Sense::click())
                        .truncate(),
                );
                if hand(resp)
                    .on_hover_text(format!("Abrir a conversa de @{}", m.spec.name))
                    .clicked()
                {
                    acts.push(Act::Open(m.spec.session_id));
                }
            }
        });
        ui.add_space(theme::SPACE_XS);
        const LEGEND_H: f32 = 26.0;
        let avail = ui.available_size();
        let (rect, area) = ui.allocate_exact_size(
            Vec2::new(avail.x, (avail.y - LEGEND_H).max(180.0)),
            Sense::click(),
        );
        let painter = ui.painter_at(rect);
        let pointer = area.hover_pos();
        rect_box(
            &painter,
            rect,
            theme::ROW_RADIUS,
            p.surface,
            Stroke::new(1.0, p.border),
        );
        let font = FontId::proportional(theme::FS_SMALL);
        let touched = |name: &str| {
            g.edges
                .iter()
                .any(|x| (x.from == name || x.to == name) && (draw_all || !x.broadcast))
        };
        let shown: Vec<_> = g
            .nodes
            .iter()
            .filter(|n| !hide_idle || n.name == COORDINATOR || n.posts > 0 || touched(&n.name))
            .collect();
        let half = Vec2::new(
            (rect.width() / 2.0 - 78.0).max(30.0),
            (rect.height() / 2.0 - 30.0).max(30.0),
        );
        let pills: Vec<_> = shown
            .iter()
            .map(|n| {
                let galley = measure_text(&painter, &format!("@{}", n.name), font.clone());
                let ease = |axis, v| {
                    ease_to(
                        ui.ctx(),
                        Id::unique(("swarm-node", &id, &n.name, axis)),
                        v,
                        theme::MOTION_PAGE,
                    )
                };
                let c = rect.center()
                    + Vec2::new(ease("x", n.pos.0) * half.x, ease("y", n.pos.1) * half.y);
                (
                    Rect::from_center_size(c, Vec2::new(galley.size().x + 36.0, 28.0)),
                    galley,
                )
            })
            .collect();
        let now_s = ui.input(|i| i.time);
        let current = if self.swarm.ui.replay.is_some() {
            points.get(cur).copied()
        } else {
            points.last().copied()
        };
        if let Some(n) = current
            && self.swarm.ui.edge_pulse.is_none_or(|(m, _)| m != n)
        {
            let at = if self.swarm.ui.edge_pulse.is_some() && motion(ui.ctx(), 1.0) > 0.0 {
                now_s
            } else {
                f64::NEG_INFINITY
            };
            self.swarm.ui.edge_pulse = Some((n, at));
        }
        let pulse = self
            .swarm
            .ui
            .edge_pulse
            .filter(|(_, at)| now_s - at < EDGE_PULSE_S)
            .and_then(|(n, at)| {
                e.entries
                    .binary_search_by_key(&n, |x| x.n)
                    .ok()
                    .map(|i| (&e.entries[i], ((now_s - at) / EDGE_PULSE_S) as f32))
            });
        if pulse.is_some() {
            ui.ctx().request_repaint();
        }
        let hovered_edge: Option<usize> = ui.data(|d| d.get_temp(area.id.with("edge")));
        let near = paint_graph_edges(
            &painter,
            &g.edges,
            &shown,
            &pills,
            draw_all,
            pointer,
            hovered_edge,
            pulse,
            &p,
        );
        for (n, (r, galley)) in shown.iter().zip(&pills) {
            let state = if n.removed {
                State::Removed
            } else {
                states.get(&n.name).copied().unwrap_or(State::Waiting)
            };
            let speaking = author.as_ref() == Some(&n.name);
            let resp = ui.interact(*r, ids::swarm_node(&id, &n.name), Sense::click());
            let tip = format!(
                "@{}: {}, {}",
                n.name,
                plural(n.posts as usize, "post", "posts"),
                state_label(state).to_lowercase()
            );
            ax_btn(&resp, &tip);
            let h = hover_anim(ui, &resp);
            let radius = r.height() / 2.0;
            rect_fill(
                &painter,
                *r,
                radius as u8,
                p.raised.lerp_to_gamma(p.highlight, h),
            );
            if !n.removed {
                rect_fill(&painter, *r, radius as u8, theme::raised_fill(&p));
            }
            let line = if speaking {
                Stroke::new(1.6, p.accent)
            } else {
                Stroke::new(1.0, p.border_strong)
            };
            if n.plain_posts > 0 && !speaking {
                let mut pts = rounded_rect_points(*r, radius);
                pts.extend(pts.first().copied());
                painter.extend(Shape::dashed_line(&pts, line, 2.0, 3.0));
            } else {
                painter.rect_stroke(
                    *r,
                    CornerRadius::same(radius as u8),
                    line,
                    egui::StrokeKind::Inside,
                );
            }
            let dot = pos2(r.left() + 14.0, r.center().y);
            if live {
                paint_state_dot_pulse(ui, &painter, dot, 4.0, state, &p, Color32::TRANSPARENT);
            } else if speaking {
                painter.circle_filled(dot, 4.0, p.accent);
            } else {
                painter.circle_stroke(dot, 3.4, Stroke::new(1.3, p.text3));
            }
            galley_mid_y(
                &painter,
                r.left() + 25.0,
                r.center().y,
                galley.clone(),
                if n.removed { p.text3 } else { p.ink },
            );
            focus_ring(ui, &resp, *r, radius as u8, &p);
            let member_sid = e
                .roster
                .get(&n.name)
                .map(|m| m.spec.session_id)
                .filter(|s| *s > 0 && self.store.session(*s).is_some());
            let full_tip = if member_sid.is_some() {
                format!("{tip}\nClique para filtrar o Quadro · Dois cliques para abrir a conversa")
            } else {
                format!("{tip}\nClique para ver os posts no Quadro")
            };
            let resp = hand(resp).on_hover_text(full_tip);
            if resp.double_clicked()
                && let Some(msid) = member_sid
            {
                acts.push(Act::Open(msid));
            } else if resp.clicked() {
                acts.push(Act::Filter(n.name.clone()));
            }
        }
        let over_pill = pointer.is_some_and(|q| pills.iter().any(|(r, _)| r.contains(q)));
        let near = near.filter(|_| !over_pill).map(|(_, k)| k);
        ui.data_mut(|d| match near {
            Some(k) => {
                d.insert_temp(area.id.with("edge"), k);
            }
            None => d.remove::<usize>(area.id.with("edge")),
        });
        if near != hovered_edge {
            ui.ctx().request_repaint();
        }
        if let Some(edge) = near.and_then(|k| g.edges.get(k)) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let calls = plural(edge.count as usize, "chamada", "chamadas");
            let clicked = area.clicked();
            area.on_hover_text_at_pointer(format!(
                "{calls} de @{} para @{}\nClique para ver as conversas entre os dois",
                edge.from, edge.to
            ));
            if clicked {
                acts.push(Act::FilterPair(edge.from.clone(), edge.to.clone()));
            }
        }
        paint_graph_legend(ui, avail.x, LEGEND_H, &p);
    }

    pub(super) fn swarm_summary_refresh(&mut self, e: &Engine) {
        let head = e
            .roster
            .members
            .iter()
            .filter(|m| m.spec.role == Role::Narrator)
            .map(|m| m.last_post_n)
            .max()
            .unwrap_or(0);
        if self
            .swarm
            .ui
            .summary
            .as_ref()
            .is_some_and(|(s, h, _)| s == e.id() && *h == head)
        {
            return;
        }
        let file = e.dir.join("view.json");
        let mut on_disk = match std::fs::metadata(&file).map(|m| m.len()) {
            Ok(len) if len > view::VIEW_MAX as u64 => Err(format!(
                "o resumo tem {len} bytes, acima do limite de {}",
                view::VIEW_MAX
            )),
            Ok(_) => std::fs::read(&file)
                .map_err(|err| format!("não consegui ler o resumo: {err}"))
                .and_then(|b| view::validate_view(&b).map(Some)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("não consegui ler o resumo: {err}")),
        };
        if let Some(v) = view::latest_view(&e.entries, &e.roster)
            && on_disk.as_ref().ok().and_then(|x| x.as_ref()) != Some(&v)
        {
            on_disk = view::save_view(&e.dir, &v).map(|()| Some(v));
        }
        self.swarm.ui.summary = Some((e.id().to_string(), head, on_disk));
    }

    pub(super) fn swarm_summary(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.theme.palette;
        self.swarm_summary_refresh(e);
        let narrator = e.roster.active().any(|m| m.spec.role == Role::Narrator);
        let v = match self.swarm.ui.summary.as_ref().map(|x| &x.2) {
            Some(Ok(Some(v))) => v.clone(),
            Some(Err(why)) => {
                lbl_w(
                    ui,
                    format!("O resumo gravado não pôde ser mostrado: {why}."),
                    theme::FS_SMALL,
                    p.danger,
                );
                return;
            }
            _ => {
                let text = if narrator {
                    "O narrador ainda não postou um resumo."
                } else {
                    "Sem narrador neste swarm. Peça um ao coordenador para ver o resumo aqui."
                };
                if empty_state(
                    ui,
                    &p,
                    "📄",
                    text,
                    (!narrator).then_some("Abrir a conversa do coordenador"),
                ) {
                    open_coord(acts, e);
                }
                return;
            }
        };
        let cite = |ui: &mut Ui, c: &str, acts: &mut Vec<Act>| {
            let c = c.trim();
            let tip = if c.starts_with('#') {
                "Ir a este post no Quadro"
            } else {
                "Ver os posts deste agente no Quadro"
            };
            if hand(text_link(ui, c, theme::FS_SMALL, &p))
                .on_hover_text(tip)
                .clicked()
            {
                if let Some(n) = c.strip_prefix('#').and_then(|n| n.parse().ok()) {
                    acts.push(Act::Jump(n));
                } else if let Some(name) = c.strip_prefix('@') {
                    acts.push(Act::Filter(name.into()));
                }
            }
        };
        let item =
            |ui: &mut Ui, lead: &dyn Fn(&mut Ui), text: &str, c: &str, acts: &mut Vec<Act>| {
                ui.horizontal_top(|ui| {
                    lead(ui);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        cite(ui, c, acts);
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                            lbl_w(ui, text, theme::FS_UI, p.ink)
                        });
                    });
                });
                ui.add_space(theme::SPACE_XS);
            };
        scroll_v(ui, ("swarm-summary", e.id()), p.sidebar, |ui| {
            if !v.goal.is_empty() {
                lbl(ui, "Objetivo", theme::FS_CAPTION, p.text3);
                wrap_label(ui, &v.goal, theme::medium(theme::FS_READ), p.ink, false);
                ui.add_space(theme::SPACE_M);
            }
            if !v.phase.is_empty() {
                lbl(ui, "Fase", theme::FS_CAPTION, p.text3);
                lbl_w(ui, &v.phase, theme::FS_UI, p.text2);
                ui.add_space(theme::SPACE_M);
            }
            if !v.fronts.is_empty() {
                group_label(ui, &p, "Frentes de trabalho", v.fronts.len(), None);
                for f in &v.fronts {
                    let (ink, fill) = match f.state {
                        FrontState::Active => (p.ink, p.border),
                        FrontState::Done => (p.text3, p.border),
                        FrontState::Blocked | FrontState::Failed => (p.danger, p.border),
                        FrontState::Review => (p.text2, p.border),
                        FrontState::Queued => (p.text3, p.hover),
                    };
                    item(
                        ui,
                        &|ui| {
                            let w = tag_width(ui.painter(), FrontState::Review.label());
                            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
                            paint_tag(ui.painter(), r.left_center(), f.state.label(), ink, fill);
                        },
                        &f.title,
                        &f.cite,
                        acts,
                    );
                }
                ui.add_space(theme::SPACE_S);
            }
            for (title, list, glyph, color) in [
                ("Precisa de atenção", &v.attention, "alert", p.warning),
                ("Riscos", &v.risks, "ⓘ", p.text3),
            ] {
                if !list.is_empty() {
                    group_label(ui, &p, title, list.len(), None);
                    for i in list {
                        item(
                            ui,
                            &|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(18.0, 20.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), glyph, 14.0, color);
                            },
                            &i.text,
                            &i.cite,
                            acts,
                        );
                    }
                    ui.add_space(theme::SPACE_S);
                }
            }
            if v.from_n > 0 {
                ui.add_space(theme::SPACE_XS);
                ui.horizontal(|ui| {
                    lbl(ui, "Do resumo do narrador,", theme::FS_CAPTION, p.text3);
                    cite(ui, &format!("#{}", v.from_n), acts);
                });
            }
        });
    }

    pub(super) fn swarm_data(&mut self, ui: &mut Ui, e: &Engine) {
        let p = self.theme.palette;
        let roster = self.swarm.ui.data_roster;
        let lines: Rc<[String]> = if roster {
            let sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                e.title().hash(&mut h);
                e.meta.budget_tokens.hash(&mut h);
                e.meta.max_members.hash(&mut h);
                for m in &e.roster.members {
                    m.spec.name.hash(&mut h);
                    m.spec.model.hash(&mut h);
                    m.spec.role_line.hash(&mut h);
                    m.last_post_n.hash(&mut h);
                    m.posts.hash(&mut h);
                    m.removed.hash(&mut h);
                    m.paused.hash(&mut h);
                }
                h.finish()
            };
            let key = (
                e.id().to_string(),
                e.roster.members.len(),
                e.entries.len(),
                e.meta.stopped,
                sig,
            );
            if let Some((ck, cached)) = &self.swarm.ui.data_roster_lines
                && ck == &key
            {
                Rc::clone(cached)
            } else {
                let members: Vec<_> = e.roster.members.iter().map(|m| {
                    serde_json::json!({
                        "name": m.spec.name, "role": m.spec.role.word(), "role_line": m.spec.role_line,
                        "session": m.spec.session_id, "model": m.spec.model, "created_by": m.spec.created_by,
                        "workspace": format!("{:?}", m.spec.workspace).to_lowercase(), "with": m.spec.with,
                        "readonly": m.spec.readonly, "added_at": m.added_n, "brief": m.brief_n,
                        "posts": m.posts, "last_post": m.last_post_n, "removed": m.removed, "paused": m.paused,
                    })
                }).collect();
                let all = serde_json::json!({
                    "swarm": e.id(), "title": e.title(), "head": e.roster.head,
                    "stopped": e.meta.stopped, "budget_tokens": e.meta.budget_tokens, "members": members
                });
                let built: Rc<[String]> = serde_json::to_string_pretty(&all)
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_string)
                    .collect();
                self.swarm.ui.data_roster_lines = Some((key, Rc::clone(&built)));
                built
            }
        } else {
            Rc::from([])
        };
        let total = if roster { lines.len() } else { e.entries.len() };
        ui.horizontal(|ui| {
            if let Some(k) = segmented(
                ui,
                &p,
                Id::unique("swarm-data"),
                200.0,
                &[("Quadro", None), ("Registro", None)],
                roster as usize,
            ) {
                self.swarm.ui.data_roster = k == 1;
            }
            lbl(
                ui,
                plural(total, "linha", "linhas"),
                theme::FS_SMALL,
                p.text3,
            );
            rtl(ui, |ui| {
                if Btn::new("Copiar tudo", Kind::Secondary)
                    .small()
                    .icon("⧉", p.text2)
                    .show(ui, &p)
                    .clicked()
                {
                    let text = if roster {
                        lines.join("\n")
                    } else {
                        e.entries
                            .iter()
                            .filter_map(|x| serde_json::to_string(x).ok())
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    ui.ctx().copy_text(text);
                    self.toast_with(
                        if roster {
                            "Registro copiado."
                        } else {
                            "Quadro copiado."
                        },
                        ToastIcon::Ok,
                        None,
                    );
                }
            });
        });
        ui.add_space(theme::SPACE_M);
        let mut copied = false;
        card(
            ui,
            p.code_bg,
            p.border,
            theme::BLOCK_RADIUS,
            theme::CARD_PAD,
            |ui| {
                let out = ScrollArea::vertical()
                    .id_salt(("swarm-data", e.id(), roster))
                    .auto_shrink([false, false])
                    .stick_to_bottom(!roster)
                    .show_rows(ui, CODE_ROW_H, total, |ui, range| {
                        ui.set_width(ui.available_width() - SCROLL_GUTTER);
                        for i in range {
                            let line = if roster {
                                lines[i].clone()
                            } else {
                                serde_json::to_string(&e.entries[i]).unwrap_or_default()
                            };
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), CODE_ROW_H),
                                Sense::click(),
                            );
                            ax_btn(&resp, &format!("Copiar a linha {}", i + 1));
                            focus_ring(ui, &resp, r, theme::RADIUS_XS, &p);
                            let h = row_hover(ui, ui.painter(), r, &resp, theme::RADIUS_XS, &p);
                            paint_elided(
                                ui.painter(),
                                pos2(r.left() + 4.0, r.center().y),
                                &line,
                                FontId::monospace(theme::MONO_SMALL),
                                p.text2.lerp_to_gamma(p.ink, h),
                                r.width() - 8.0,
                            );
                            let resp = resp.on_hover_ui(|ui| {
                                if !roster
                                    && let Ok(pretty) = serde_json::to_string_pretty(&e.entries[i])
                                {
                                    ui.label(format!("{pretty}\n\nClique para copiar esta linha"));
                                } else {
                                    ui.label("Clique para copiar esta linha");
                                }
                            });
                            if resp.clicked() {
                                ui.ctx().copy_text(line);
                                copied = true;
                            }
                        }
                    });
                scroll_fades(ui, &out, p.code_bg);
            },
        );
        if copied {
            self.toast_with("Linha copiada.", ToastIcon::Ok, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_graph_edges(
    pt: &Painter,
    edges: &[view::Edge],
    shown: &[&view::Node],
    pills: &[(Rect, std::sync::Arc<egui::Galley>)],
    draw_all: bool,
    pointer: Option<Pos2>,
    hovered_edge: Option<usize>,
    pulse: Option<(&Line, f32)>,
    p: &Palette,
) -> Option<(f32, usize)> {
    let pill_by_name: HashMap<&str, Rect> = shown
        .iter()
        .enumerate()
        .map(|(i, n)| (n.name.as_str(), pills[i].0))
        .collect();
    let mut pts: Vec<Pos2> = Vec::with_capacity(33);
    let mut near: Option<(f32, usize)> = None;
    for (k, edge) in edges.iter().enumerate() {
        if edge.broadcast && !draw_all {
            continue;
        }
        let (Some(&ra), Some(&rb)) = (
            pill_by_name.get(edge.from.as_str()),
            pill_by_name.get(edge.to.as_str()),
        ) else {
            continue;
        };
        let (a, b) = (ra.center(), rb.center());
        let d = b - a;
        let dist = d.length();
        if dist < 1.0 {
            continue;
        }
        let ctrl = a + d * 0.5 + Vec2::new(-d.y, d.x) / dist * (dist * 0.18).min(54.0);
        pts.clear();
        let ra_exp = ra.expand(2.0);
        let rb_exp = rb.expand(5.0);
        for step in 0..=32 {
            let (t, u) = (step as f32 / 32.0, 1.0 - step as f32 / 32.0);
            let q =
                (a.to_vec2() * (u * u) + ctrl.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t))
                    .to_pos2();
            if !ra_exp.contains(q) && !rb_exp.contains(q) {
                pts.push(q);
            }
        }
        if pts.len() < 2 {
            continue;
        }
        if let Some(q) = pointer {
            let d = pts
                .windows(2)
                .map(|w| dist_to_segment(q, w[0], w[1]))
                .fold(f32::INFINITY, f32::min);
            if d < 6.0 && near.is_none_or(|(best, _)| d < best) {
                near = Some((d, k));
            }
        }
        let hot = hovered_edge == Some(k);
        let color = if hot {
            p.accent
        } else if edge.broadcast {
            p.text3
        } else {
            p.text2
        };
        let stroke = Stroke::new(
            1.0 + (edge.count.min(9) as f32 - 1.0) * 0.32 + if hot { 0.8 } else { 0.0 },
            color,
        );
        if edge.broadcast {
            pt.extend(Shape::dashed_line(&pts, stroke, 5.0, 4.0));
        } else {
            pt.add(Shape::line(pts.clone(), stroke));
        }
        let tip = pts[pts.len() - 1];
        let dir = (tip - pts[pts.len() - 2]).normalized();
        let side = Vec2::new(-dir.y, dir.x);
        pt.add(Shape::convex_polygon(
            vec![
                tip + dir * 2.0,
                tip - dir * 7.0 + side * 3.8,
                tip - dir * 7.0 - side * 3.8,
            ],
            color,
            Stroke::NONE,
        ));
        if let Some((post, t)) = pulse
            && post.from == edge.from
            && post.mentions.iter().any(|m| m.to == edge.to)
        {
            let at = pts[((pts.len() - 1) as f32 * egui::emath::easing::cubic_in_out(t)) as usize];
            pt.circle_filled(at, 3.5, p.accent.gamma_multiply(1.0 - 0.4 * t));
        }
        if edge.count > 1 {
            let mid = pts[pts.len() / 2];
            pt.circle_filled(mid, 8.5, p.surface);
            paint_text(
                pt,
                mid,
                Align2::CENTER_CENTER,
                &edge.count.to_string(),
                FontId::proportional(theme::FS_CAPTION),
                p.text2,
            );
        }
    }
    near
}

fn paint_graph_legend(ui: &mut Ui, width: f32, height: f32, p: &Palette) {
    let (lr, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let pt = ui.painter_at(lr);
    let font = FontId::proportional(theme::FS_CAPTION);
    let (y, mut x) = (lr.center().y + 2.0, lr.left() + 2.0);
    enum Mark {
        Dot(Color32, bool),
        Line(Color32, f32, Option<f32>),
    }
    for (mark, text) in [
        (Mark::Dot(p.ink, true), "ativo"),
        (Mark::Dot(p.warning, true), "pedindo você"),
        (Mark::Dot(p.text3, false), "esperando"),
        (Mark::Line(p.text2, 1.6, None), "chamada"),
        (Mark::Line(p.text3, 1.3, Some(4.0)), "@all"),
        (Mark::Line(p.border_strong, 1.3, Some(2.0)), "sem chamar"),
    ] {
        match mark {
            Mark::Dot(c, filled) => {
                let pos = pos2(x + 3.5, y);
                if filled {
                    pt.circle_filled(pos, 3.4, c);
                } else {
                    pt.circle_stroke(pos, 2.8, Stroke::new(1.3, c));
                }
                x += 10.0;
            }
            Mark::Line(c, w, dash) => {
                let (seg, st) = ([pos2(x, y), pos2(x + 14.0, y)], Stroke::new(w, c));
                if let Some(d) = dash {
                    pt.extend(Shape::dashed_line(&seg, st, d, 3.0));
                } else {
                    pt.line_segment(seg, st);
                }
                x += 18.0;
            }
        }
        x = pt
            .text(pos2(x, y), Align2::LEFT_CENTER, text, font.clone(), p.text3)
            .right()
            + 10.0;
    }
}
