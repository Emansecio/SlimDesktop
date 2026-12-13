use super::*;

impl App {
    pub(super) fn swarm_agents(
        &mut self,
        ui: &mut Ui,
        e: &Engine,
        states: &HashMap<String, State>,
        pending: &[String],
        acts: &mut Vec<Act>,
    ) {
        let p = self.theme.palette;
        search_box(
            ui,
            &p,
            &mut self.swarm.ui.agents_query,
            "Buscar agentes",
            ui.available_width(),
        );
        ui.add_space(theme::SPACE_M);
        let q = self.swarm.ui.agents_query.trim().to_lowercase();
        let state = |name: &str| states.get(name).copied().unwrap_or(State::Removed);
        let members: Vec<_> = e
            .roster
            .members
            .iter()
            .filter(|m| {
                q.is_empty()
                    || m.spec.name.contains(&q)
                    || m.spec.role_line.to_lowercase().contains(&q)
                    || role_label(m.spec.role).contains(&q)
            })
            .collect();
        if members.is_empty() {
            if empty_state(
                ui,
                &p,
                "swarm",
                "Nenhum agente com esse nome.",
                Some("Limpar a busca"),
            ) {
                self.swarm.ui.agents_query.clear();
            }
            return;
        }
        let coordinator: Vec<_> = members
            .iter()
            .copied()
            .filter(|m| m.spec.name == COORDINATOR && !m.removed)
            .collect();
        let rest = |want: &dyn Fn(State) -> bool| -> Vec<_> {
            members
                .iter()
                .copied()
                .filter(|m| (m.spec.name != COORDINATOR || m.removed) && want(state(&m.spec.name)))
                .collect()
        };
        let working = rest(&|s| matches!(s, State::Working | State::NeedsYou | State::Stuck));
        let mut waiting = rest(&|s| matches!(s, State::Waiting | State::Paused | State::Failed));
        waiting.sort_by_key(|m| state(&m.spec.name) != State::Failed);
        let removed = rest(&|s| s == State::Removed);
        let models = Host::models(self, e.meta.project_id);
        let queued = &pending[..pending.len().min(QUEUE_SHOWN)];
        scroll_v(ui, ("swarm-agents", e.id()), p.sidebar, |ui| {
            for m in &coordinator {
                self.swarm_agent_row(ui, e, (m, state(&m.spec.name)), (&models, queued), acts);
            }
            for (label, list) in [("Trabalhando", &working), ("Esperando", &waiting)] {
                if !list.is_empty() {
                    ui.add_space(theme::SPACE_S);
                    group_label(ui, &p, label, list.len(), None);
                    for m in list {
                        self.swarm_agent_row(
                            ui,
                            e,
                            (m, state(&m.spec.name)),
                            (&models, queued),
                            acts,
                        );
                    }
                }
            }
            if !removed.is_empty() {
                ui.add_space(theme::SPACE_S);
                let open = self.swarm.ui.show_removed || !q.is_empty();
                if group_label(ui, &p, "Removidos", removed.len(), Some(open)) {
                    self.swarm.ui.show_removed = !self.swarm.ui.show_removed;
                }
                if open {
                    for m in &removed {
                        self.swarm_agent_row(ui, e, (m, State::Removed), (&models, queued), acts);
                    }
                }
            }
            ui.add_space(theme::SPACE_M);
        });
    }

    pub(super) fn swarm_agent_row(
        &mut self,
        ui: &mut Ui,
        e: &Engine,
        (m, state): (&crate::swarm::roster::Member, State),
        (models, queued): (&[String], &[String]),
        acts: &mut Vec<Act>,
    ) {
        let p = self.theme.palette;
        let (name, sid) = (&m.spec.name, m.spec.session_id);
        let session = self.store.session(sid);
        let gone = session.is_none();
        let selected = self.store.selected_session == Some(sid);
        let model = session
            .and_then(|s| s.model_override.clone())
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| {
                if m.spec.model.is_empty() {
                    "modelo padrão".into()
                } else {
                    m.spec.model.clone()
                }
            });
        let live_info = self.swarm_live_info(sid);
        let ask = self
            .asks
            .get(&sid)
            .filter(|_| !queued.contains(name))
            .map(|a| (a.kind, a.text.clone()));
        let land = m
            .land
            .as_ref()
            .filter(|(s, _)| *s == LandState::Asked && !m.removed)
            .map(|(_, d)| d.clone());
        let last = (m.last_post_n > 0)
            .then(|| {
                e.entries
                    .binary_search_by_key(&m.last_post_n, |x| x.n)
                    .ok()
                    .map(|i| e.entries[i].at_ms)
            })
            .flatten();
        let owns = m.spec.workspace != Workspace::Same;
        let removed = state == State::Removed;
        let out = egui::Frame::new()
            .fill(if selected { p.hover } else { Color32::TRANSPARENT })
            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
            .inner_margin(Margin::symmetric(theme::SPACE_M as i8, theme::SPACE_S as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, pr) = ui.allocate_exact_size(Vec2::splat(AGENT_PLATE), if gone { Sense::hover() } else { Sense::click() });
                    paint_plate(ui.painter(), r, name, &p, Some(state), p.sidebar);
                    if state == State::Working {
                        paint_live_pulse(ui, ui.painter(), r.right_bottom() - Vec2::splat(2.5), 3.6, state_color(state, &p));
                    }
                    let open_tip = format!("Abrir a conversa de @{name}");
                    let mut clicked_open = !gone && hand(pr).on_hover_text(&open_tip).clicked();
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        ui.horizontal(|ui| {
                            let name_resp = ui.add(
                                Label::new(RichText::new(format!("@{name}")).font(theme::medium(theme::FS_UI)).color(if removed { p.text3 } else { p.ink }))
                                    .sense(Sense::click()),
                            );
                            clicked_open |= !gone && hand(name_resp).on_hover_text(&open_tip).clicked();
                            lbl(ui, role_label(m.spec.role), theme::FS_CAPTION, p.text3);
                            rtl(ui, |ui| {
                                let dots = icon_button(ui, "⋯", "Opções do agente", &p);
                                popup_menu(&dots, ACTION_MENU_W, |ui| {
                                    if !gone && menu_item(ui, &p, "↗", "Abrir a conversa", "").clicked() {
                                        acts.push(Act::Open(sid));
                                    }
                                    if menu_item(ui, &p, "⌕", "Ver os posts no Quadro", "").clicked() {
                                        acts.push(Act::Filter(name.clone()));
                                    }
                                    if removed {
                                        return;
                                    }
                                    if !models.is_empty() {
                                        menu_rule(ui, &p);
                                        for x in models {
                                            if (MenuRow { lead: Some(("cpu", p.text2)), title: &format!("Usar {x}"), selected: *x == model, ..MenuRow::default() }).show(ui, &p).clicked() && *x != model {
                                                acts.push(Act::Model(name.clone(), x.clone()));
                                            }
                                        }
                                    }
                                    menu_rule(ui, &p);
                                    if owns && menu_item(ui, &p, "⇄", "Integrar o trabalho na sua pasta", "").clicked() {
                                        acts.push(Act::Land(name.clone()));
                                    }
                                    if state == State::Working && menu_item(ui, &p, "✕", "Parar o turno de agora", "").clicked() {
                                        acts.push(Act::Stop(sid));
                                    }
                                    if name != COORDINATOR && menu_danger(ui, &p, "🗑", "Remover do swarm").clicked() {
                                        acts.push(Act::Remove(name.clone()));
                                    }
                                });
                                lbl_t(ui, &model, theme::FS_CAPTION, p.text3);
                            });
                        });
                        if !m.spec.role_line.is_empty() {
                            lbl_w(ui, &m.spec.role_line, theme::FS_SMALL, p.text2);
                        }
                        let mut line = egui::text::LayoutJob::default();
                        let small = |c| TextFormat::simple(f_sm(), c);
                        let word = if gone && removed { "Removido, sessão apagada" } else { state_label(state) };
                        line.append(word, 0.0, small(state_color(state, &p)));
                        if let Some(when) = live_info.elapsed.clone().or_else(|| last.map(|at| store::relative_time(at, store::now_ms()))) {
                            line.append(&format!(" · {when}"), 0.0, small(p.text3));
                        }
                        ui.add(Label::new(line).truncate()).on_hover_ui(|ui| {
                            let mut facts = Vec::new();
                            if live_info.tokens > 0 {
                                facts.push(fmt_tokens(live_info.tokens).to_string());
                            }
                            facts.push(if m.posts == 0 { "sem posts".into() } else { format!("último post #{}", m.last_post_n) });
                            if owns && !removed {
                                facts.push("pasta própria".into());
                            }
                            facts.extend(m.spec.channels.iter().map(|c| format!("#{c}")));
                            ui.label(facts.join(" · "));
                        });
                    });
                    if clicked_open {
                        acts.push(Act::Open(sid));
                    }
                });
                if state == State::Working && (live_info.headline.is_some() || live_info.preview.is_some()) {
                    ui.add_space(theme::SPACE_S);
                    let stream_out = ui.horizontal(|ui| {
                        ui.add_space(AGENT_PLATE + ui.spacing().item_spacing.x);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            live_stream_lines(ui, live_info.headline.as_deref(), live_info.preview.as_deref(), live_info.is_code, &p);
                        });
                    });
                    let sr = stream_out.response.rect;
                    ui.painter().vline(sr.left() + AGENT_PLATE, sr.y_range(), Stroke::new(1.5, p.border_strong));
                }
                if let Some((kind, text)) = &ask {
                    ui.add_space(theme::SPACE_S);
                    lbl_m(ui, if *kind == AskKind::Approval { "Pede permissão" } else { "Pergunta a você" }, theme::FS_SMALL, p.ink);
                    let font = if *kind == AskKind::Approval { FontId::monospace(theme::MONO) } else { f_sm() };
                    wrap_label(ui, &agent::clip(text, ASK_SHOWN_MAX), font, p.ink, false);
                    if *kind == AskKind::Approval && !fits_whole(text) {
                        lbl(ui, "O pedido não cabe aqui. Abra a conversa para ler inteiro antes de permitir.", theme::FS_SMALL, p.text2);
                    }
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| paint_ask_buttons(ui, sid, *kind, text, false, &p, acts));
                }
                if let Some(what) = &land {
                    ui.add_space(theme::SPACE_S);
                    lbl_m(ui, "Integrar o trabalho na sua pasta?", theme::FS_SMALL, p.ink);
                    lbl_w(ui, what, theme::FS_SMALL, p.text2);
                    self.swarm_land_preview(ui, sid, &m.land_head);
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| {
                        if btn_sm(ui, "Integrar", Kind::Primary, &p).clicked() {
                            acts.push(Act::LandAnswer(name.clone(), true));
                        }
                        if btn_sm(ui, "Recusar", Kind::Secondary, &p).clicked() {
                            acts.push(Act::LandAnswer(name.clone(), false));
                        }
                    });
                }
                let notice = match state {
                    State::Stuck => Some(("Sem dar sinal há um bom tempo. Abra a conversa para ver onde parou, ou pare o turno pelo menu.".into(), p.danger)),
                    State::Paused => Some(("A cota deste modelo acabou. Troque o modelo no menu ⋯, ou escreva para ele quando a cota voltar.".into(), p.text2)),
                    State::Failed => e.failure(name).map(|err| (format!("O último turno acabou com erro: {err}"), p.danger)),
                    _ => None,
                };
                if let Some((msg, color)) = notice {
                    ui.add_space(theme::SPACE_XS);
                    lbl_w(ui, msg, theme::FS_SMALL, color);
                    if state == State::Failed {
                        ui.add_space(theme::SPACE_XS);
                        ui.horizontal(|ui| {
                            if btn_sm(ui, "Tentar de novo", Kind::Primary, &p)
                                .on_hover_text("Ele continua de onde parou, com o que chegou no quadro desde então")
                                .clicked()
                            {
                                acts.push(Act::Retry(name.clone()));
                            }
                            if !gone && btn_sm(ui, "Abrir a conversa", Kind::Ghost, &p).clicked() {
                                acts.push(Act::Open(sid));
                            }
                        });
                    }
                }
            });
        out.response.widget_info(|| {
            WidgetInfo::labeled(
                egui::Role::Group,
                true,
                format!(
                    "@{name}, {}, {}",
                    role_label(m.spec.role),
                    state_label(state)
                ),
            )
        });
        if self.swarm.ui.scroll_to.as_ref() == Some(name) {
            ui.scroll_to_rect(out.response.rect, Some(Align::Center));
            self.swarm.ui.scroll_to = None;
        }
        ui.add_space(theme::SPACE_XXS);
    }

    pub(super) fn swarm_done_card(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.theme.palette;
        let (id, head) = (e.id().to_string(), e.roster.head);
        if let Some((s, h, rx)) = &self.swarm.ui.done_left_rx
            && *s == id
            && *h == head
        {
            match rx.try_recv() {
                Ok(left) => {
                    self.swarm.ui.done_left = Some((id.clone(), head, left.into()));
                    self.swarm.ui.done_left_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.swarm.ui.done_left_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self
            .swarm
            .ui
            .done_left
            .as_ref()
            .is_none_or(|(s, h, _)| *s != id || *h != head)
        {
            if cfg!(test) {
                let left: Vec<_> = e
                    .roster
                    .active()
                    .filter(|m| {
                        m.spec.workspace != Workspace::Same
                            && Host::work_pending(self, m.spec.session_id)
                                .is_ok_and(|w| !w.is_empty())
                    })
                    .map(|m| m.spec.name.clone())
                    .collect();
                self.swarm.ui.done_left = Some((id, head, left.into()));
            } else if self
                .swarm
                .ui
                .done_left_rx
                .as_ref()
                .is_none_or(|(s, h, _)| *s != id || *h != head)
            {
                let targets: Vec<(String, crate::swarm::worktree::Work)> = e
                    .roster
                    .active()
                    .filter(|m| m.spec.workspace != Workspace::Same)
                    .filter_map(|m| {
                        let w = self.store.session(m.spec.session_id)?.work.clone()?;
                        Some((m.spec.name.clone(), w))
                    })
                    .collect();
                if targets.is_empty() {
                    self.swarm.ui.done_left = Some((id, head, Rc::from(Vec::new())));
                } else {
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let left: Vec<String> = targets
                            .into_iter()
                            .filter(|(_, w)| {
                                crate::swarm::worktree::pending(w).is_ok_and(|p| !p.is_empty())
                            })
                            .map(|(n, _)| n)
                            .collect();
                        let _ = tx.send(left);
                        crate::agent::wake();
                    });
                    self.swarm.ui.done_left_rx = Some((id, head, rx));
                }
            }
        }
        let left = self
            .swarm
            .ui
            .done_left
            .as_ref()
            .map(|x| x.2.clone())
            .unwrap_or_else(|| Rc::from(Vec::new()));
        let done_n = e.roster.done_n;
        let last = e
            .entries
            .iter()
            .rev()
            .filter(|x| x.n <= done_n)
            .find(|x| x.kind == LineKind::Post && x.from == COORDINATOR);
        let took = e
            .entries
            .iter()
            .find(|x| x.n == done_n)
            .map(|x| x.at_ms.saturating_sub(e.meta.created_ms));
        let spent = format!("{} tokens", agent::int_br(e.tokens(self)));
        let mut hide = false;
        card(
            ui,
            p.surface,
            p.border,
            theme::CARD_RADIUS,
            theme::CARD_PAD,
            |ui| {
                ui.horizontal(|ui| {
                    lbl_m(ui, "Trabalho concluído", theme::FS_UI, p.ink);
                    let mut facts =
                        vec![spent, plural(e.roster.members.len(), "agente", "agentes")];
                    if let Some(ms) = took {
                        facts.insert(0, view::span_text(ms));
                    }
                    ui.label(tabular(ui, &facts.join(" · "), theme::FS_SMALL, p.text3));
                    rtl(ui, |ui| {
                        hide = icon_button(ui, "✕", "Esconder este cartão", &p).clicked();
                    });
                });
                if let Some(x) = last {
                    ui.add_space(theme::SPACE_XS);
                    lbl_w(ui, agent::clip(&x.text, 600), theme::FS_SMALL, p.text2);
                }
                if !left.is_empty() {
                    ui.add_space(theme::SPACE_S);
                    let names: Vec<_> = left.iter().map(|n| format!("@{n}")).collect();
                    lbl(
                        ui,
                        format!(
                            "Ainda não integrado: {}. Integre pela aba Agentes antes de arquivar, ou o trabalho fica só na pasta própria de cada um.",
                            names.join(", ")
                        ),
                        theme::FS_SMALL,
                        p.warning,
                    );
                }
                ui.add_space(theme::SPACE_M);
                ui.horizontal(|ui| {
                    if e.roster
                        .members
                        .iter()
                        .any(|m| m.spec.role == Role::Narrator)
                        && btn_sm(ui, "Ver o resumo", Kind::Secondary, &p).clicked()
                    {
                        self.swarm.ui.tab = SwarmTab::Summary;
                    }
                    if !left.is_empty()
                        && btn_sm(ui, "Ir para Agentes", Kind::Secondary, &p).clicked()
                    {
                        self.swarm.ui.scroll_to = left.first().cloned();
                        self.swarm.ui.tab = SwarmTab::Agents;
                    }
                    if btn_sm(ui, "Arquivar as sessões", Kind::Ghost, &p)
                        .on_hover_text("Tira as sessões do swarm da barra lateral; nada é apagado")
                        .clicked()
                    {
                        acts.push(Act::Archive);
                    }
                });
            },
        );
        if hide {
            self.swarm.ui.done_hidden = true;
        }
        ui.add_space(theme::SPACE_M);
    }

    pub(super) fn swarm_queue(
        &mut self,
        ui: &mut Ui,
        e: &Engine,
        pending: &[String],
        acts: &mut Vec<Act>,
    ) {
        if pending.is_empty() {
            return;
        }
        let p = self.theme.palette;
        let mut go_to: Option<String> = None;
        let out = card(
            ui,
            p.surface,
            p.border_strong,
            theme::CARD_RADIUS,
            theme::CARD_PAD,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    paint_icon(ui.painter(), icon.center(), "alert", 13.0, p.text2);
                    lbl_m(
                        ui,
                        format!(
                            "Precisa de você · {}",
                            plural(pending.len(), "pedido", "pedidos")
                        ),
                        theme::FS_SMALL,
                        p.ink,
                    );
                });
                for name in pending.iter().take(QUEUE_SHOWN) {
                    let Some(m) = e.roster.get(name) else {
                        continue;
                    };
                    let sid = m.spec.session_id;
                    let ask = self.asks.get(&sid).map(|a| (a.kind, a.text.clone()));
                    let which = self
                        .asks
                        .get(&sid)
                        .map_or_else(|| m.land_head.clone(), |a| a.id.clone());
                    let enter = appear(
                        ui,
                        Id::unique(("swarm-queue", e.id(), name, which)),
                        theme::MOTION_PAGE,
                    );
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| {
                        ui.multiply_opacity(enter);
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        paint_plate(ui.painter(), r, name, &p, None, p.raised);
                        let (what, full_what) = match &ask {
                            Some((kind, t)) => {
                                let verb = if *kind == AskKind::Approval {
                                    "pede permissão"
                                } else {
                                    "pergunta"
                                };
                                (
                                    format!(
                                        "@{name} {verb}: {}",
                                        agent::clip(t.lines().next().unwrap_or(""), 120)
                                    ),
                                    format!("@{name} {verb}:\n{}", agent::clip(t, ASK_SHOWN_MAX)),
                                )
                            }
                            None => {
                                let msg = format!("@{name} quer integrar o trabalho na sua pasta");
                                (msg.clone(), msg)
                            }
                        };
                        rtl(ui, |ui| {
                            match &ask {
                                Some((kind, t)) => {
                                    paint_ask_buttons(ui, sid, *kind, t, true, &p, acts)
                                }
                                None if btn_sm(ui, "Ver o que entra", Kind::Secondary, &p)
                                    .clicked() =>
                                {
                                    go_to = Some(name.clone())
                                }
                                None => {}
                            }
                            ltr(ui, |ui| {
                                lbl_t(ui, &what, theme::FS_SMALL, p.text2)
                                    .on_hover_text(&full_what);
                            });
                        });
                    });
                }
                if pending.len() > QUEUE_SHOWN
                    && text_link(
                        ui,
                        &format!("e mais {} na aba Agentes", pending.len() - QUEUE_SHOWN),
                        theme::FS_SMALL,
                        &p,
                    )
                    .clicked()
                {
                    go_to = pending.get(QUEUE_SHOWN).cloned();
                }
            },
        );
        out.response.widget_info(|| {
            WidgetInfo::labeled(
                egui::Role::Group,
                true,
                format!(
                    "Precisa de você, {}",
                    plural(pending.len(), "pedido", "pedidos")
                ),
            )
        });
        if let Some(name) = go_to {
            self.swarm.ui.scroll_to = Some(name);
            self.swarm.ui.tab = SwarmTab::Agents;
        }
        ui.add_space(theme::SPACE_M);
    }

    pub(super) fn swarm_limits_menu(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.theme.palette;
        let b = icon_button(ui, "⚙", "Limites e dados do swarm", &p);
        let mut open = false;
        popup_menu(&b, 260.0, |ui| {
            open = true;
            let draft = self.swarm.ui.limits.get_or_insert_with(|| limits_draft(e));
            lbl_m(ui, "Limites do swarm", theme::FS_UI, p.ink);
            field_label(ui, "Teto em milhões de tokens", &p);
            text_field(ui, &mut draft[0], "vazio: sem teto");
            field_label(ui, "Máximo de agentes ativos", &p);
            text_field(ui, &mut draft[1], "");
            ui.add_space(theme::SPACE_XS);
            lbl(
                ui,
                format!("Gasto até agora: {} tokens.", agent::int_br(e.tokens(self))),
                theme::FS_SMALL,
                p.text3,
            );
            ui.add_space(theme::SPACE_M);
            let draft = self.swarm.ui.limits.clone().unwrap_or_default();
            if btn_sm(ui, "Salvar", Kind::Primary, &p).clicked() {
                match parse_limits(&draft[0], &draft[1]) {
                    Ok((tokens, max)) => acts.push(Act::Limits(tokens, max)),
                    Err(t) => self.toast_error(t),
                }
            }
            ui.add_space(theme::SPACE_S);
            menu_rule(ui, &p);
            ui.add_space(theme::SPACE_XXS);
            if (MenuRow {
                lead: Some(("📄", p.text2)),
                title: "Dados brutos",
                desc: "O quadro e o registro em JSON",
                ..MenuRow::default()
            })
            .show(ui, &p)
            .clicked()
            {
                self.swarm.ui.tab = SwarmTab::Data;
                ui.close();
            }
        });
        if !open {
            self.swarm.ui.limits = None;
        }
    }

    pub(in crate::app) fn swarm_land_preview(&mut self, ui: &mut Ui, sid: u64, head: &str) {
        let p = self.theme.palette;
        if head.is_empty() {
            return;
        }
        let key = (sid, head.to_string());
        if let Some(rx) = self.swarm.ui.diff_rx.get(&key) {
            match rx.try_recv() {
                Ok(stat) => {
                    self.swarm.ui.diff_rx.remove(&key);
                    self.swarm.ui.diffs.insert(key.clone(), stat);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.swarm.ui.diff_rx.remove(&key);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.swarm.ui.diffs.contains_key(&key) {
            if cfg!(test) {
                let stat = match self.store.session(sid).and_then(|s| s.work.as_ref()) {
                    Some(w) => crate::swarm::worktree::diffstat(w, head),
                    None => Err("sem pasta própria".into()),
                };
                self.swarm.ui.diffs.insert(key.clone(), stat);
            } else {
                if !self.swarm.ui.diff_rx.contains_key(&key) {
                    match self.store.session(sid).and_then(|s| s.work.clone()) {
                        Some(w) => {
                            let head_owned = head.to_string();
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let stat = crate::swarm::worktree::diffstat(&w, &head_owned);
                                let _ = tx.send(stat);
                                crate::agent::wake();
                            });
                            self.swarm.ui.diff_rx.insert(key.clone(), rx);
                        }
                        None => {
                            self.swarm
                                .ui
                                .diffs
                                .insert(key.clone(), Err("sem pasta própria".into()));
                        }
                    }
                }
                if !self.swarm.ui.diffs.contains_key(&key) {
                    lbl(ui, "Verificando alterações…", theme::FS_SMALL, p.text3);
                    return;
                }
            }
        }
        let (files, total) = match &self.swarm.ui.diffs[&key] {
            Ok((files, total)) => (files, *total),
            Err(err) => {
                lbl(
                    ui,
                    format!("Não consegui ver o que muda: {err}."),
                    theme::FS_SMALL,
                    p.text2,
                );
                return;
            }
        };
        if total == 0 {
            lbl(ui, "Nenhum arquivo muda.", theme::FS_SMALL, p.text2);
            return;
        }
        let mono = |t: String, c| {
            RichText::new(t)
                .font(FontId::monospace(theme::MONO_SMALL))
                .color(c)
        };
        let (add, del, rest) = diff_total(files, total);
        let open = self.swarm.ui.diff_open.contains(&sid);
        ui.add_space(theme::SPACE_XXS);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(mono(format!("+{add}"), p.success));
            ui.label(mono(format!("\u{2212}{del}"), p.danger));
            lbl(ui, &rest, theme::FS_SMALL, p.text2);
            if text_link(
                ui,
                if open {
                    "Esconder os arquivos"
                } else {
                    "Ver os arquivos"
                },
                theme::FS_SMALL,
                &p,
            )
            .clicked()
                && !self.swarm.ui.diff_open.remove(&sid)
            {
                self.swarm.ui.diff_open.insert(sid);
            }
        });
        if !open {
            return;
        }
        card(
            ui,
            p.surface,
            p.border,
            theme::BLOCK_RADIUS,
            theme::CARD_PAD,
            |ui| {
                let out = ScrollArea::vertical()
                    .id_salt(("swarm-diff", sid))
                    .max_height(220.0)
                    .show(ui, |ui| {
                        let cell =
                            |ui: &mut Ui, w, t, c| ui.add_sized([w, 16.0], Label::new(mono(t, c)));
                        for f in files {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                match (f.added, f.removed) {
                                    (Some(a), Some(r)) => {
                                        cell(ui, 44.0, format!("+{a}"), p.success);
                                        cell(ui, 44.0, format!("\u{2212}{r}"), p.danger);
                                    }
                                    _ => {
                                        cell(ui, 94.0, "binário".into(), p.text3);
                                    }
                                }
                                ui.add(Label::new(mono(f.path.clone(), p.ink)).truncate())
                                    .on_hover_text(&f.path);
                            });
                        }
                        if total > files.len() {
                            lbl(
                                ui,
                                format!(
                                    "e mais {}",
                                    plural(total - files.len(), "arquivo", "arquivos")
                                ),
                                theme::FS_SMALL,
                                p.text3,
                            );
                        }
                    });
                scroll_fades(ui, &out, p.surface);
            },
        );
    }
}
