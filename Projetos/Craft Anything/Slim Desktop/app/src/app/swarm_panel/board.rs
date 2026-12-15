use super::*;

impl App {
    /// O swarm (aberto no app) da sessão.
    pub(in crate::app) fn swarm_of(&self, sid: u64) -> Option<String> {
        self.store
            .session(sid)
            .and_then(|s| s.swarm.as_ref())
            .map(|l| l.id.clone())
            .filter(|id| self.swarm.engines.contains_key(id))
    }

    /// O painel do swarm ocupa o lugar do painel do projeto.
    pub(in crate::app) fn swarm_panel_shown(&self) -> bool {
        self.swarm.ui.open
            && self
                .store
                .selected_session
                .is_some_and(|s| self.swarm_of(s).is_some())
    }

    /// Estado do agente desta sessão, para a bolinha da sidebar (o coordenador não tem).
    #[cfg(test)]
    pub(in crate::app) fn swarm_agent_state(&self, sid: u64) -> Option<State> {
        let l = self.store.session(sid)?.swarm.as_ref()?;
        (l.member != COORDINATOR)
            .then(|| {
                self.swarm
                    .engines
                    .get(&l.id)
                    .map(|e| e.state(&l.member, self))
            })
            .flatten()
    }

    pub(in crate::app) fn toast_ok_err(&mut self, res: Result<String, String>) {
        if let Some(msg) = self.toast_result(res) {
            self.toast_with(msg, ToastIcon::Ok, None);
        }
    }

    /// Resumo ao vivo do turno em andamento de uma sessão de swarm.
    pub(in crate::app) fn swarm_live_info(&self, sid: u64) -> AgentLiveInfo {
        let tokens = self.session_spend(sid).0;
        if !self.busy(sid) {
            return AgentLiveInfo {
                headline: None,
                preview: None,
                is_code: false,
                elapsed: None,
                tokens,
            };
        }
        let elapsed = self
            .watch
            .get(&sid)
            .map(|w| fmt_elapsed(w.elapsed(self.now_s())));
        let headline = self
            .doing_now(sid)
            .label()
            .or_else(|| Some("Aguardando resposta…".into()));
        let clip_last = |lines: &[String]| {
            lines
                .iter()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| agent::clip(l.trim(), 140))
        };
        let tail = || self.live_tail.get(&sid).and_then(|l| clip_last(l));
        let (preview, is_code) = match self.store.session(sid).and_then(|s| s.messages.last()) {
            Some(Msg::Tool {
                input,
                output: None,
                ..
            }) => (
                tail().or_else(|| {
                    let t = short_target(input);
                    (!t.is_empty()).then(|| agent::clip(t.trim(), 140))
                }),
                true,
            ),
            Some(Msg::Assistant { text }) | Some(Msg::Thinking { text, .. }) => (
                text.lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| agent::clip(l.trim(), 140)),
                false,
            ),
            _ => (tail(), true),
        };
        AgentLiveInfo {
            headline,
            preview,
            is_code,
            elapsed,
            tokens,
        }
    }

    pub(super) fn swarm_pending(&self, e: &Engine) -> Vec<String> {
        e.roster
            .active()
            .filter(|m| {
                self.asks.contains_key(&m.spec.session_id)
                    || matches!(m.land, Some((LandState::Asked, _)))
            })
            .map(|m| m.spec.name.clone())
            .collect()
    }

    pub(in crate::app) fn swarm_remove_agent(&mut self, swarm: &str, name: &str) {
        if let Some(r) = self.with_engine(swarm, |e, app| e.person_remove(name, app)) {
            self.toast_ok_err(r.map(|()| format!("@{name} saiu do swarm.")));
        }
    }

    pub(in crate::app) fn swarm_session_deleted(&mut self, sid: u64) {
        if let Some(id) = self.swarm_of(sid) {
            let empty_after = self.with_engine(&id, |e, app| {
                e.session_deleted(sid, app);
                let alive = e.roster.members.iter().any(|m| {
                    m.spec.session_id != sid && app.store.session(m.spec.session_id).is_some()
                });
                (!alive).then(|| e.dir.clone())
            });
            if let Some(Some(dir)) = empty_after {
                self.swarm.engines.remove(&id);
                crate::swarm::inprocess::evict_swarm(&dir);
            }
        }
    }

    pub(in crate::app) fn swarm_panel(&mut self, ui: &mut Ui) {
        let Some(id) = self.store.selected_session.and_then(|s| self.swarm_of(s)) else {
            return;
        };
        let Some(mut e) = self.swarm.engines.remove(&id) else {
            return;
        };
        let mut acts = Vec::new();
        self.swarm_panel_body(ui, &e, &mut acts);
        let mut archived = false;
        for a in acts {
            if matches!(a, Act::Archive) {
                archived = true;
            }
            self.swarm_act(&mut e, a);
        }
        if !archived {
            self.swarm.engines.insert(id, e);
        }
    }

    pub(in crate::app) fn swarm_act(&mut self, e: &mut Engine, act: Act) {
        match act {
            Act::Open(s) => {
                if self.store.session(s).is_some() {
                    self.select_session(s);
                } else {
                    self.toast("A sessão deste agente já foi removida.");
                }
            }
            Act::Stop(s) => {
                let waited = !self.runs.contains_key(&s) && self.waiting.contains_key(&s);
                App::stop(self, s);
                if waited {
                    e.halted(s);
                }
            }
            Act::Ask(s, ok) => {
                if let Some(a) = self.asks.remove(&s) {
                    let (r, m) = if ok {
                        (Reply::Approve, "Você permitiu")
                    } else {
                        (Reply::Reject, "Você recusou")
                    };
                    self.answer_ask(s, a, r, m);
                }
            }
            Act::Model(name, model) => {
                let r = e.person_model(&name, &model, self);
                self.toast_ok_err(r.map(|()| format!("@{name} agora usa {model}.")));
            }
            Act::Retry(name) => {
                let r = e.person_retry(&name, self);
                self.toast_result(r);
            }
            Act::Land(name) => {
                let r = e.person_land(&name, self);
                self.toast_result(r);
            }
            Act::LandAnswer(name, ok) => {
                let r = e.land_decided(&name, ok, self);
                self.toast_ok_err(r);
            }
            Act::Remove(name) => {
                let Some(m) = e.roster.get(&name) else { return };
                let lose = if m.spec.workspace == Workspace::Same {
                    "Ele para de trabalhar e sai do swarm.".to_string()
                } else if let Some(w) = Host::work_pending(self, m.spec.session_id)
                    .ok()
                    .filter(|w| !w.is_empty())
                {
                    format!(
                        "A pasta própria dele é apagada, com o que não foi integrado ({}).",
                        crate::swarm::worktree::describe(&w)
                    )
                } else {
                    "Ele sai do swarm e a pasta própria dele é apagada.".to_string()
                };
                self.dlg.dialog = Some(Dialog::RemoveAgent {
                    swarm: e.id().into(),
                    name,
                    lose,
                });
            }
            Act::Filter(name) => {
                self.swarm.ui.agent = Some(name);
                self.swarm.ui.pair = None;
                self.swarm.ui.tab = SwarmTab::Board;
            }
            Act::FilterPair(a, b) => {
                self.swarm.ui.agent = Some(a);
                self.swarm.ui.pair = Some(b);
                self.swarm.ui.channel = None;
                self.swarm.ui.tab = SwarmTab::Board;
            }
            Act::Limits(tokens, max) => {
                let r = e.person_limits(tokens, max, self);
                if self.toast_result(r).is_some() {
                    self.swarm.ui.limits = None;
                    self.toast_with("Limites do swarm salvos.", ToastIcon::Ok, None);
                }
            }
            Act::Archive => {
                if !e.meta.stopped {
                    e.stop(self, crate::swarm::engine::Stop::Person);
                }
                let mut n = 0usize;
                for m in &e.roster.members {
                    if let Some(s) = self
                        .store
                        .session_mut(m.spec.session_id)
                        .filter(|s| !s.archived)
                    {
                        s.archived = true;
                        n += 1;
                    }
                }
                self.mark_dirty();
                self.swarm.ui.open = false;
                crate::swarm::inprocess::evict_swarm(&e.dir);
                let suf = if n == 1 { "arquivada" } else { "arquivadas" };
                self.toast_with(
                    format!(
                        "{} do swarm {suf}. Elas ficam nas arquivadas do projeto.",
                        plural(n, "sessão", "sessões")
                    ),
                    ToastIcon::Ok,
                    None,
                );
            }
            Act::Jump(n) => {
                self.swarm.ui.tab = SwarmTab::Board;
                self.swarm.ui.clear_filters();
                self.swarm.ui.jump = Some(n);
            }
        }
    }

    pub(super) fn swarm_panel_body(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.theme.palette;
        self.swarm.ui.enter(e.id());
        self.drawn.workspace = true;
        let states: HashMap<String, State> = e
            .roster
            .members
            .iter()
            .map(|m| (m.spec.name.clone(), e.state(&m.spec.name, self)))
            .collect();
        let live = !e.meta.stopped
            && states
                .values()
                .any(|s| matches!(s, State::Working | State::NeedsYou));
        let pending = self.swarm_pending(e);
        self.ensure_board_meta(e);
        let posts = self
            .swarm
            .ui
            .board_meta
            .as_ref()
            .map_or(0, |m| m.post_count);
        let tab = self.swarm.ui.tab;
        #[cfg(test)]
        {
            self.swarm.ui.drawn = Some(tab);
        }
        egui::Frame::new()
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.surface_switcher_controls(ui, RightSurface::Swarm);
                    let title = if e.title().is_empty() { "" } else { e.title() };
                    if !title.is_empty() {
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - 160.0).max(40.0));
                            ui.add(
                                Label::new(
                                    RichText::new(title)
                                        .font(FontId::proportional(theme::FS_SMALL))
                                        .color(p.text2),
                                )
                                .truncate(),
                            )
                            .on_hover_text(title);
                        });
                    }
                    let (word, color) = if e.meta.stopped {
                        ("Parado", p.text3)
                    } else if !live && e.is_done() {
                        ("Concluído", p.text2)
                    } else if live {
                        ("Ao vivo", p.ink)
                    } else {
                        ("Em espera", p.text3)
                    };
                    let g = measure_text(ui.painter(), word, FontId::proportional(theme::FS_SMALL));
                    let (r, resp) =
                        ui.allocate_exact_size(Vec2::new(g.size().x + 20.0, 22.0), Sense::hover());
                    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Status, true, word));
                    let dot = pos2(r.left() + 6.0, r.center().y);
                    if live {
                        ui.painter().circle_filled(dot, 3.0, color);
                        paint_live_pulse(ui, ui.painter(), dot, 3.0, color);
                    } else {
                        ui.painter()
                            .circle_stroke(dot, 3.0, Stroke::new(1.3, color));
                    }
                    galley_mid_y(
                        ui.painter(),
                        r.left() + 18.0,
                        r.center().y,
                        g,
                        if live { p.text2 } else { p.text3 },
                    );
                    rtl(ui, |ui| {
                        if icon_button(ui, "✕", "Fechar painel (⌘⌥B)", &p).clicked() {
                            self.swarm.ui.open = false;
                            self.store.settings.show_workspace = false;
                            self.mark_dirty();
                        }
                        self.swarm_limits_menu(ui, e, acts);
                    });
                });
                ui.add_space(theme::SPACE_M);
                self.swarm_queue(ui, e, &pending, acts);
                if tab == SwarmTab::Data {
                    ui.horizontal(|ui| {
                        if icon_button(ui, "←", "Voltar ao quadro", &p).clicked() {
                            self.swarm.ui.tab = SwarmTab::Board;
                        }
                        lbl_m(ui, "Dados brutos", theme::FS_UI, p.ink);
                    });
                } else {
                    let labels = [
                        format!("Quadro\t{posts}"),
                        format!("Agentes\t{}", e.roster.active().count()),
                        "Grafo".into(),
                        "Resumo".into(),
                    ];
                    let items: Vec<_> = labels
                        .iter()
                        .enumerate()
                        .map(|(i, l)| {
                            (
                                l.as_str(),
                                (i == 1 && !pending.is_empty()).then_some(("alert", p.text2)),
                            )
                        })
                        .collect();
                    let now = TABS.iter().position(|t| *t == tab).unwrap_or(0);
                    let filter = (tab == SwarmTab::Board).then(|| {
                        match (&self.swarm.ui.agent, &self.swarm.ui.pair) {
                            (Some(a), Some(b)) => format!("@{a} \u{2194} @{b}"),
                            (Some(a), None) => format!("@{a}"),
                            _ => "Agente".into(),
                        }
                    });
                    ui.horizontal(|ui| {
                        let filter = filter
                            .as_deref()
                            .map(|f| Btn::new(f, Kind::Secondary).small().chevron());
                        let tools_w = filter.as_ref().map_or(0.0, |b| {
                            b.width(ui)
                                + 2.0 * theme::ICON_BUTTON
                                + 3.0 * ui.spacing().item_spacing.x
                        });
                        if let Some(k) = segmented(
                            ui,
                            &p,
                            ids::swarm_tabs(),
                            ui.available_width() - tools_w,
                            &items,
                            now,
                        ) {
                            self.swarm.ui.tab = TABS[k];
                        }
                        if let Some(filter) = filter {
                            self.swarm_board_tools(ui, e, filter);
                        }
                    });
                }
                let now = TABS.iter().position(|t| *t == tab).unwrap_or(TABS.len());
                ui.add_space(theme::SPACE_M);
                tab_enter(ui, ids::swarm_tabs(), now, |ui| match tab {
                    SwarmTab::Board => self.swarm_board(ui, e, &states, live, acts),
                    SwarmTab::Agents => {
                        self.swarm_agents(ui, e, &states, &pending, acts);
                        self.swarm.ui.scroll_to = None;
                    }
                    SwarmTab::Graph => self.swarm_graph(ui, e, &states, acts),
                    SwarmTab::Summary => self.swarm_summary(ui, e, acts),
                    SwarmTab::Data => self.swarm_data(ui, e),
                });
            });
    }

    pub(super) fn swarm_board_tools(&mut self, ui: &mut Ui, e: &Engine, filter: Btn) {
        let p = self.theme.palette;
        let search_id = board_search_id();
        let open = !self.swarm.ui.query.is_empty() || temp_flag(ui, search_id);
        let stip = if open {
            "Fechar a busca"
        } else {
            "Buscar nos posts"
        };
        if icon_toggle(ui, "⌕", stip, &p, open).clicked() {
            self.swarm.ui.query.clear();
            ui.data_mut(|d| {
                d.insert_temp(search_id, !open);
                if !open {
                    d.insert_temp(search_id, ());
                }
            });
        }
        let b = filter
            .show(ui, &p)
            .on_hover_text("Mostrar só os posts de ou para um agente");
        popup_menu(&b, ACTION_MENU_W, |ui| {
            if menu_choice(
                ui,
                &p,
                "Todos os agentes",
                "",
                self.swarm.ui.agent.is_none(),
            ) {
                self.swarm.ui.agent = None;
                self.swarm.ui.pair = None;
            }
            for m in &e.roster.members {
                let name = &m.spec.name;
                let cur = self.swarm.ui.agent.as_ref() == Some(name);
                if menu_choice(ui, &p, &format!("@{name}"), role_label(m.spec.role), cur) {
                    self.swarm.ui.agent = Some(name.clone());
                    self.swarm.ui.pair = None;
                    self.swarm.ui.channel = None;
                }
            }
        });
        let follow = self.swarm.ui.follow;
        let ftip = if follow {
            "Seguindo o post mais novo (clique para parar)"
        } else {
            "Seguir o post mais novo"
        };
        if icon_toggle(ui, "⌄", ftip, &p, follow).clicked() {
            self.swarm.ui.follow = !follow;
        }
    }

    pub(super) fn swarm_board(
        &mut self,
        ui: &mut Ui,
        e: &Engine,
        states: &HashMap<String, State>,
        live: bool,
        acts: &mut Vec<Act>,
    ) {
        let p = self.theme.palette;
        let id = e.id().to_string();
        let channels: Vec<String> = e.roster.channels.iter().map(|c| c.name.clone()).collect();
        if !self.swarm.ui.query.is_empty() || temp_flag(ui, board_search_id()) {
            let field = search_box(
                ui,
                &p,
                &mut self.swarm.ui.query,
                "Buscar nos posts",
                ui.available_width(),
            );
            if ui
                .data_mut(|d| d.remove_temp::<()>(board_search_id()))
                .is_some()
            {
                field.request_focus();
            }
            ui.add_space(theme::SPACE_M);
        }
        let frame = ui.ctx().cumulative_frame_nr();
        let head_n = e
            .entries
            .iter()
            .rev()
            .find(|x| view::shown(x))
            .map_or(0, |x| x.n);
        let st = &mut self.swarm.ui;
        let on_screen = st.board_frame.is_some_and(|f| f + 1 >= frame);
        if !on_screen || st.news.as_ref().is_some_and(|(s, _)| *s != id) {
            st.news = st
                .seen
                .get(&id)
                .filter(|n| **n < head_n)
                .map(|n| (id.clone(), n + 1));
        }
        st.board_frame = Some(frame);
        let (now_s, enter_s) = (ui.input(|i| i.time), motion(ui.ctx(), theme::MOTION_MOVE));
        if let Some(seen) = st
            .seen
            .get(&id)
            .copied()
            .filter(|n| on_screen && *n < head_n && enter_s > 0.0)
        {
            st.arrival = Some((seen, now_s));
        }
        st.seen.insert(id.clone(), head_n);
        let news = st.news.as_ref().map_or(0, |(_, n)| *n);
        if !live && e.is_done() && !e.meta.stopped && !self.swarm.ui.done_hidden {
            self.swarm_done_card(ui, e, acts);
        }
        if !channels.is_empty() {
            swarm_board_chips(&mut self.swarm.ui, ui, &e.entries, &channels, news, &p);
            ui.add_space(theme::SPACE_M);
        }
        self.ensure_board_meta(e);
        let (narrators, parsed_views) = self
            .swarm
            .ui
            .board_meta
            .as_ref()
            .map(|m| (Rc::clone(&m.narrators), Rc::clone(&m.parsed_views)))
            .unwrap_or_else(|| (Rc::new(HashSet::new()), Rc::new(HashMap::new())));
        let st = &mut self.swarm.ui;
        let searching = !st.query.trim().is_empty();
        let width = (ui.available_width() - SCROLL_GUTTER).max(160.0);
        let key = RowsKey {
            swarm: id.clone(),
            query: st.query.trim().to_lowercase(),
            agent: st.agent.clone(),
            pair: st.pair.clone(),
            channel: st.channel.clone(),
            width: width as u32,
            news,
            compact: self.store.settings.compact_chat,
            open_notes: sorted(&st.notes_open),
        };
        st.rows.update(&e.entries, &narrators, key);
        if st.rows.rows.is_empty() {
            #[cfg(test)]
            {
                st.drawn_rows = 0;
            }
            swarm_board_empty(ui, st, e, &p, acts);
            return;
        }
        let now_ms = store::now_ms();
        let replay_n = st
            .replay
            .as_ref()
            .zip(st.points.as_ref())
            .and_then(|(r, (s, _, pts))| (*s == id).then(|| pts.get(r.i).copied()).flatten());
        if replay_n.is_some() && replay_n != st.replay_shown {
            st.jump = replay_n;
        }
        st.replay_shown = replay_n;
        let jump = st.jump.take();
        if jump.is_some() {
            st.follow = false;
        }
        let active_now: Vec<_> = e
            .roster
            .active()
            .filter(|m| states.get(&m.spec.name) == Some(&State::Working))
            .map(|m| {
                (
                    m.spec.name.clone(),
                    m.spec.session_id,
                    self.swarm_live_info(m.spec.session_id),
                )
            })
            .collect();
        let live_bar_h = match active_now.as_slice() {
            [] => 0.0,
            [one] if one.2.preview.is_some() => 54.0,
            _ => 38.0,
        };
        let (d, wrap) = (
            density(self.store.settings.compact_chat),
            width - GUTTER_L - GUTTER_R,
        );
        let st = &mut self.swarm.ui;
        let mut area = ScrollArea::vertical()
            .id_salt(("swarm-board", &id))
            .auto_shrink([false, false])
            .stick_to_bottom(st.follow);
        if live_bar_h > 0.0 {
            area = area.max_height((ui.available_height() - live_bar_h - 6.0).max(120.0));
        }
        let painter = ui.painter().clone();
        let measure = |rows: &mut BoardRows, s: usize, end: usize| {
            rows.measure_range(
                &painter, &e.entries, &narrators, searching, &p, wrap, d, s, end,
            );
        };
        let len = st.rows.rows.len();
        if let Some(n) = jump {
            let k = st.rows.rows.partition_point(|r| r.end < n).min(len - 1);
            measure(&mut st.rows, k.saturating_sub(8), k + 26);
            area = area.vertical_scroll_offset((st.rows.rows[k].top - 48.0).max(0.0));
            st.flash = Some((e.entries[st.rows.rows[k].idx as usize].n, now_s));
        } else if st.follow {
            measure(&mut st.rows, len.saturating_sub(32), len);
        } else {
            let sy = egui::scroll_area::State::load(
                ui.ctx(),
                ui.make_persistent_id(("swarm-board", &id)),
            )
            .map_or(0.0, |s| s.clamped_offset().y);
            let est = st
                .rows
                .rows
                .partition_point(|r| r.top + r.h < sy)
                .min(len.saturating_sub(1));
            measure(&mut st.rows, est.saturating_sub(4), est + 45);
        }
        let arrival = st.arrival.filter(|(_, at)| ((now_s - at) as f32) < enter_s);
        st.arrival = arrival;
        let flash = st.flash.filter(|(_, at)| now_s - at < FLASH_S);
        if flash.is_some() || arrival.is_some() {
            ui.ctx().request_repaint();
        } else {
            st.flash = None;
        }
        let env = BoardEnv {
            e,
            id: &id,
            width,
            d,
            searching,
            now_s,
            now_ms,
            enter_s,
            arrival,
            flash,
            states,
            parsed_views: &parsed_views,
            notes_open: &st.notes_open,
            p: &p,
        };
        let job_key: BoardJobKey = (
            id.clone(),
            wrap.round() as i32,
            p.ink,
            p.accent,
            p.hover,
            searching,
            (d.line * 10.0).round() as i32,
        );
        if st.post_jobs.key.as_ref() != Some(&job_key) {
            st.post_jobs.key = Some(job_key);
            st.post_jobs.entries.clear();
        }
        let rows = &st.rows;
        let post_jobs = &mut st.post_jobs;
        let mut out_state = BoardDrawOut::default();
        let out = area.show_viewport(ui, |ui, vp| {
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(width, rows.total.max(vp.height())),
                Sense::hover(),
            );
            let first = rows.rows.partition_point(|r| r.top + r.h < vp.min.y);
            for (rel, row) in rows.rows[first..].iter().enumerate() {
                if row.top > vp.max.y {
                    break;
                }
                let row_idx = first + rel;
                if !row.measured {
                    out_state.unmeasured = Some(match out_state.unmeasured {
                        Some((lo, hi)) => (lo.min(row_idx), hi.max(row_idx + 1)),
                        None => (row_idx, row_idx + 1),
                    });
                }
                let x = &e.entries[row.idx as usize];
                #[cfg(test)]
                {
                    out_state.drawn += 1;
                    if out_state.drawn == 1 {
                        out_state.drawn_first = x.n;
                    }
                }
                paint_board_row(ui, &env, x, row, rect, post_jobs, &mut out_state, acts);
            }
        });
        scroll_fades(ui, &out, p.sidebar);
        if let Some((us, ue)) = out_state.unmeasured {
            measure(&mut self.swarm.ui.rows, us, ue);
            ui.ctx().request_repaint();
        }
        if !active_now.is_empty() {
            swarm_board_live_bar(ui, &id, &active_now, &p, acts);
        }
        if out_state.open_summary {
            self.swarm.ui.tab = SwarmTab::Summary;
        }
        if let Some(n) = out_state.fold_toggle
            && !self.swarm.ui.notes_open.remove(&n)
        {
            self.swarm.ui.notes_open.insert(n);
        }
        #[cfg(test)]
        {
            self.swarm.ui.drawn_rows = out_state.drawn;
            self.swarm.ui.drawn_first = out_state.drawn_first;
        }
        if let Some(t) = out_state.copied {
            self.toast_with(t, ToastIcon::Ok, None);
        }
    }

    fn ensure_board_meta(&mut self, e: &Engine) {
        let head = e.roster.head;
        let fresh = self
            .swarm
            .ui
            .board_meta
            .as_ref()
            .is_some_and(|m| m.swarm == e.id() && m.head == head);
        if fresh {
            return;
        }
        let narrators: HashSet<String> = e
            .roster
            .members
            .iter()
            .filter(|m| m.spec.role == Role::Narrator)
            .map(|m| m.spec.name.clone())
            .collect();
        let mut post_count = 0usize;
        let mut parsed_views = HashMap::new();
        for x in &e.entries {
            if x.kind == LineKind::Post {
                post_count += 1;
                if narrators.contains(&x.from) {
                    parsed_views.insert(x.n, view::parse_view(&x.text, x.n));
                }
            }
        }
        self.swarm.ui.board_meta = Some(BoardMetaCache {
            swarm: e.id().to_string(),
            head,
            post_count,
            narrators: Rc::new(narrators),
            parsed_views: Rc::new(parsed_views),
        });
    }

    pub(in crate::app) fn swarm_agent_banner(&mut self, ui: &mut Ui, sid: u64) {
        let Some(l) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.clone())
            .filter(|l| l.member != COORDINATOR)
        else {
            return;
        };
        let Some(e) = self.swarm.engines.get(&l.id) else {
            return;
        };
        let p = self.theme.palette;
        let coord_sid = e
            .roster
            .get(COORDINATOR)
            .map(|m| m.spec.session_id)
            .filter(|&csid| self.store.session(csid).is_some());
        let state = e.state(&l.member, self);
        let member = e.roster.get(&l.member);
        let role = member.map_or(role_label(l.role), |m| role_label(m.spec.role));
        let owns = member.is_some_and(|m| m.spec.workspace != Workspace::Same && !m.removed);
        let live_info = self.swarm_live_info(sid);
        let mut go_coord = false;
        let row_out = ui.horizontal(|ui| {
            if coord_sid.is_some()
                && text_link(ui, "← Voltar ao coordenador", theme::FS_SMALL, &p)
                    .on_hover_text("Voltar para a conversa principal do @coordinator")
                    .clicked()
            {
                go_coord = true;
            }
            rtl(ui, |ui| {
                let status = match (state, &live_info.elapsed) {
                    (State::Working, Some(el)) => format!("{} · {el}", state_label(state)),
                    _ => state_label(state).to_string(),
                };
                ui.label(tabular(
                    ui,
                    &status,
                    theme::FS_CAPTION,
                    state_color(state, &p),
                ));
                let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                paint_state_dot_pulse(
                    ui,
                    ui.painter(),
                    dr.center(),
                    3.0,
                    state,
                    &p,
                    Color32::TRANSPARENT,
                );
                lbl(
                    ui,
                    if owns {
                        format!("{role} · pasta própria")
                    } else {
                        role.into()
                    },
                    theme::FS_CAPTION,
                    p.text3,
                );
            });
        });
        ui.painter().hline(
            row_out.response.rect.x_range(),
            row_out.response.rect.bottom() + 6.0,
            Stroke::new(1.0, p.border),
        );
        ui.add_space(theme::SPACE_L);
        if go_coord && let Some(csid) = coord_sid {
            self.select_session(csid);
        }
    }

    pub(in crate::app) fn swarm_footer(&mut self, ui: &mut Ui, sid: u64) {
        if self.swarm_panel_shown() {
            return;
        }
        let Some(l) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.clone())
            .filter(|l| l.member == COORDINATOR)
        else {
            return;
        };
        let Some(e) = self.swarm.engines.get(&l.id) else {
            return;
        };
        let p = self.theme.palette;
        let working: Vec<_> = e
            .roster
            .active()
            .filter(|m| m.spec.name != COORDINATOR && e.state(&m.spec.name, self) == State::Working)
            .map(|m| m.spec.name.clone())
            .collect();
        let pending = self.swarm_pending(e);
        if working.is_empty() && pending.is_empty() {
            return;
        }
        let mut parts = Vec::new();
        if let [one] = working.as_slice() {
            parts.push(format!("@{one} trabalhando"));
        } else if !working.is_empty() {
            parts.push(format!("{} agentes trabalhando", working.len()));
        }
        if !pending.is_empty() {
            parts.push(format!(
                "{} aguardando você",
                plural(pending.len(), "pedido", "pedidos")
            ));
        }
        let mut open_panel = false;
        ui.add_space(theme::SPACE_M);
        ui.horizontal(|ui| {
            let color = if pending.is_empty() { p.ink } else { p.warning };
            alloc_dot_pulse(ui, 12.0, 3.0, color, true, true);
            lbl(
                ui,
                parts.join(" · "),
                theme::FS_SMALL,
                if pending.is_empty() {
                    p.text2
                } else {
                    p.warning
                },
            );
            ui.add_space(theme::SPACE_S);
            open_panel = text_link(ui, "Abrir painel", theme::FS_SMALL, &p).clicked();
        });
        if open_panel {
            self.swarm.ui.open = true;
        }
    }

    /// Só para as fotos de conferência e os testes: um swarm de exemplo.
    pub fn demo_swarm(&mut self, root: PathBuf, tab: &str) -> Option<String> {
        use crate::swarm::{
            board::Board,
            mentions,
            roster::{APP, Control, MemberSpec, Role::*, Workspace::*},
        };
        let sid = self.store.selected_session?;
        let pid = self.store.session(sid)?.project_id;
        let agent = self.store.project(pid)?.agent;
        let _ = std::fs::remove_dir_all(&root);
        self.swarm.root = root.clone();
        let engine = Engine::create(&root, pid, sid, agent, "opus").ok()?;
        let (id, dir) = (engine.id().to_string(), engine.dir.clone());
        self.store.session_mut(sid)?.swarm =
            Some(store::SwarmLink::new(id.clone(), COORDINATOR, Coordinator));
        let board = Board::at(&dir);
        let mut roster = engine.roster.clone();
        let t0 = store::now_ms().saturating_sub(42 * 60_000);
        let (mut clock, mut sessions) = (0u64, HashMap::new());
        for (name, role, line, model, workspace) in [
            (
                "backend",
                Worker,
                "Auditoria do login e dos tokens",
                "sonnet",
                Same,
            ),
            (
                "writer",
                Worker,
                "Corrige o que a auditoria achar, na cópia dele",
                "sonnet",
                Copy,
            ),
            (
                "check",
                Verifier,
                "Roda os testes e confere cada correção",
                "haiku",
                Same,
            ),
            (
                "scribe",
                Narrator,
                "Mantém o resumo do trabalho",
                "haiku",
                Same,
            ),
            ("docs", Worker, "Atualiza o README", "haiku", Same),
        ] {
            let s = self.store.add_session(pid);
            let x = self.store.session_mut(s)?;
            x.title = format!("@{name}");
            x.swarm = Some(store::SwarmLink::new(id.clone(), name, role));
            x.model_override = Some(model.into());
            sessions.insert(name, s);
            let member = MemberSpec {
                name: name.into(),
                role,
                role_line: line.into(),
                session_id: s,
                agent,
                model: model.into(),
                created_by: COORDINATOR.into(),
                workspace,
                readonly: role == Verifier,
                with: String::new(),
                channels: vec![],
            };
            if let Ok(e) = board.append(Line::control(APP, Control::Add { member })) {
                roster.apply(&e);
            }
        }
        let mut put = |mut e: Line, mins: u64| -> u64 {
            clock += mins;
            e.at_ms = t0 + clock * 60_000;
            if e.kind == LineKind::Post
                && !roster.get(&e.from).is_some_and(|m| m.spec.role == Narrator)
            {
                e.mentions = mentions::resolve(&e.text, &e.from, &roster)
                    .map(|r| r.mentions)
                    .unwrap_or_default();
            }
            board
                .append(e)
                .map(|e| {
                    roster.apply(&e);
                    e.n
                })
                .unwrap_or(0)
        };
        let post = |put: &mut dyn FnMut(Line, u64) -> u64, from, text: &str, mins| {
            put(Line::post(from, text, vec![]), mins)
        };
        put(
            Line::control(
                APP,
                Control::Title {
                    title: "Auditoria do login".into(),
                },
            ),
            0,
        );
        post(
            &mut put,
            COORDINATOR,
            "@backend audit src/auth.rs: token expiry, session revocation and what gets logged. Touch nothing. Done = a list of issues with file:line.",
            1,
        );
        post(
            &mut put,
            COORDINATOR,
            "@docs wait for the fixes, then update the README section on sessions.",
            0,
        );
        let found = post(
            &mut put,
            "backend",
            "@coordinator three issues: tokens never expire (src/auth.rs:88), logout keeps the refresh token (src/auth.rs:131), and the password is logged on failure (src/auth.rs:57).",
            6,
        );
        let writer_ask = format!(
            "@writer fix the three issues from #{found} in your copy, one commit each. @check verify each fix when it lands."
        );
        let mut seen = 0;
        for (i, (from, text, mins)) in [
            ("backend", "The third one is the worst: it reaches the shared log file.", 1),
            (COORDINATOR, writer_ask.as_str(), 2),
            ("writer", "@check expiry and logout are fixed in my copy, tests added. Working on the log line now.", 9),
            ("check", "@writer expiry passes. Logout fails: `revoke_refresh` is called after the session is dropped, see #9.", 4),
            (COORDINATOR, "@all stop touching src/auth.rs until @writer says the logout fix is in.", 1),
            ("writer", "@check reordered the calls, please run it again.", 5),
            ("docs", "Noted, drafting the README text meanwhile.", 1),
        ].into_iter().enumerate() {
            let n = post(&mut put, from, text, mins);
            if i == 3 { seen = n; }
        }
        put(
            Line::note(
                "member docs looks stuck: it has been working for 10 minutes without any output.",
                vec![],
            ),
            3,
        );
        let f1 = found + 1;
        let summary = format!(
            "goal: Audit the login and fix what it finds\nphase: fixes under review\nfront: done | Audit of src/auth.rs | #{found}\nfront: review | Token expiry | @check\nfront: active | Logout keeps the refresh token | @writer\nfront: blocked | Password in the log | #{f1}\nfront: queued | README section on sessions | @docs\nattention: Approve the test run asked by the verifier | @check\nattention: The copy of the writer waits to be integrated | @writer\nrisk: The password already reached the shared log file | #{f1}"
        );
        post(&mut put, "scribe", &summary, 1);
        post(
            &mut put,
            "check",
            "@coordinator logout passes now. Asking the person to run the full suite.",
            2,
        );
        for ctrl in [
            Control::Land {
                name: "writer".into(),
                state: LandState::Asked,
                detail: "2 commits, 3 files: src/auth.rs, tests/auth.rs, CHANGELOG.md".into(),
                head: String::new(),
            },
            Control::Remove {
                name: "docs".into(),
            },
        ] {
            put(Line::control(APP, ctrl), 0);
        }
        let mut engine = Engine::open(&dir).ok()?;
        engine.demo_failure("backend", "O motor do Slim parou sem concluir a resposta.");
        self.swarm.engines.insert(id.clone(), engine);
        self.asks.insert(
            sessions["check"],
            PendingAsk {
                id: "demo".into(),
                kind: AskKind::Approval,
                text: "cargo test --release --workspace".into(),
                options: vec![],
                draft: String::new(),
            },
        );
        let writer = sessions["writer"];
        if let Some(ws) = self.store.session_mut(writer) {
            ws.messages.extend([
                Msg::User { text: "Corrija os três problemas encontrados em src/auth.rs na sua cópia.".into(), at_ms: t0 + 10 * 60_000, model: "sonnet".into() },
                Msg::Assistant { text: "Ajustei a ordem de revogação do refresh token e removi o log de senha em `src/auth.rs`. Rodando a suíte de autenticação agora.".into() },
                Msg::Tool { id: "t1".into(), name: "bash".into(), input: "{\"command\":\"cargo test auth\"}".into(), output: None, is_error: false, started_ms: t0 + 41 * 60_000, ended_ms: 0 },
            ]);
        }
        self.live_tail.insert(
            writer,
            vec!["running 6 tests · test auth::revoke_refresh_on_logout ... ok".into()],
        );
        self.watch.insert(writer, Watch::new(self.now_s() - 24.0));
        #[cfg(unix)]
        if let Ok(h) = agent::spawn_silent(120) {
            self.runs.insert(writer, h);
        }
        self.swarm.ui.enter(&id);
        self.swarm.ui.open = tab != "closed";
        self.swarm.ui.seen.insert(id.clone(), seen);
        self.swarm.ui.tab = match tab {
            "agents" => SwarmTab::Agents,
            "graph" | "replay" => SwarmTab::Graph,
            "summary" => SwarmTab::Summary,
            "data" => SwarmTab::Data,
            _ => SwarmTab::Board,
        };
        if tab == "replay" {
            self.swarm.ui.replay = Some(Replay {
                i: 5,
                playing: false,
                due: 0.0,
            });
        }
        Some(id)
    }
}

#[derive(Default)]
struct BoardDrawOut {
    unmeasured: Option<(usize, usize)>,
    #[cfg(test)]
    drawn: usize,
    #[cfg(test)]
    drawn_first: u64,
    fold_toggle: Option<u64>,
    open_summary: bool,
    copied: Option<&'static str>,
}

struct BoardEnv<'a> {
    e: &'a Engine,
    id: &'a str,
    width: f32,
    d: Density,
    searching: bool,
    now_s: f64,
    now_ms: u64,
    enter_s: f32,
    arrival: Option<(u64, f64)>,
    flash: Option<(u64, f64)>,
    states: &'a HashMap<String, State>,
    parsed_views: &'a HashMap<u64, Option<View>>,
    notes_open: &'a HashSet<u64>,
    p: &'a Palette,
}

fn swarm_board_chips(
    st: &mut SwarmUi,
    ui: &mut Ui,
    entries: &[Line],
    channels: &[String],
    news: u64,
    p: &Palette,
) {
    // Usa o último número do quadro (inclui Control::Channel/ArchiveChannel) para invalidar
    // quando canais são criados ou arquivados sem posts novos.
    let head_n = entries.last().map_or(0, |x| x.n);
    if st
        .chan_counts
        .as_ref()
        .is_none_or(|(s, h, nw, _)| *s != st.swarm || *h != head_n || *nw != news)
    {
        st.chan_counts = Some((
            st.swarm.clone(),
            head_n,
            news,
            channel_counts(entries, channels, news).into(),
        ));
    }
    let counts = st
        .chan_counts
        .as_ref()
        .map(|x| x.3.clone())
        .unwrap_or_else(|| Rc::from(Vec::new()));
    let mut pick: Option<Option<String>> = None;
    let out = ScrollArea::horizontal()
        .id_salt(("swarm-chips", &st.swarm))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if filter_chip(ui, "Tudo", st.channel.is_none() && st.agent.is_none(), p).clicked()
                {
                    pick = Some(None);
                }
                for c in counts.iter() {
                    let base = if c.name.is_empty() {
                        "Aberto".into()
                    } else {
                        format!("#{}", c.name)
                    };
                    let label = if c.new > 0 {
                        format!("{base} {} · {} novos", c.posts, c.new)
                    } else {
                        format!("{base} {}", c.posts)
                    };
                    let on = st.channel.as_deref() == Some(c.name.as_str());
                    let r = filter_chip(ui, &label, on, p);
                    if c.new > 0 {
                        ui.painter().circle_filled(
                            pos2(r.rect.right() - 3.0, r.rect.top() + 3.0),
                            3.0,
                            p.accent,
                        );
                    }
                    if r.clicked() {
                        pick = Some((!on).then(|| c.name.clone()));
                    }
                }
            });
        });
    scroll_fades_x(ui, &out, p.sidebar);
    if let Some(c) = pick {
        st.channel = c;
        st.agent = None;
        st.pair = None;
    }
}

fn swarm_board_empty(ui: &mut Ui, st: &mut SwarmUi, e: &Engine, p: &Palette, acts: &mut Vec<Act>) {
    let filtered = !st.query.trim().is_empty() || st.agent.is_some() || st.channel.is_some();
    if filtered {
        if empty_state(
            ui,
            p,
            "⌕",
            "Nenhum post com esse filtro.",
            Some("Limpar o filtro"),
        ) {
            st.clear_filters();
        }
    } else if empty_state(
        ui,
        p,
        "⌕",
        "Nenhum post ainda. O que os agentes disserem aparece aqui.",
        Some("Abrir a conversa do coordenador"),
    ) {
        open_coord(acts, e);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_board_row(
    ui: &mut Ui,
    cx: &BoardEnv<'_>,
    x: &Line,
    row: &Row,
    rect: Rect,
    post_jobs: &mut BoardJobCache,
    out: &mut BoardDrawOut,
    acts: &mut Vec<Act>,
) {
    let (p, origin) = (cx.p, rect.min);
    let note = x.kind == LineKind::Note;
    let enter = cx
        .arrival
        .filter(|(from, _)| x.n > *from)
        .map_or(1.0, |(_, at)| {
            egui::emath::easing::cubic_out(((cx.now_s - at) as f32 / cx.enter_s).clamp(0.0, 1.0))
        });
    let mut faded = ui.painter().clone();
    faded.multiply_opacity(enter);
    let pt = &faded;
    let mut y = origin.y + row.top + (1.0 - enter) * ENTER_RISE;
    if row.news {
        let mid = y + NEWS_H / 2.0;
        let g = tracked(
            pt,
            "Novas",
            FontId::proportional(theme::FS_CAPTION),
            p.accent,
            theme::TRACK_SMALL,
        );
        let gx = rect.right() - g.size().x - 2.0;
        pt.line_segment(
            [pos2(origin.x, mid), pos2(gx - 8.0, mid)],
            Stroke::new(1.0, p.accent.gamma_multiply(0.5)),
        );
        galley_mid_y(pt, gx, mid, g, p.accent);
        y += NEWS_H;
    }
    if row.fold > 0 {
        let line = Rect::from_min_size(
            pos2(origin.x, y + 2.0),
            Vec2::new(cx.width - GUTTER_R, FOLD_H - 4.0),
        );
        if paint_fold(
            ui,
            pt,
            line,
            row.fold,
            &x.text,
            Id::unique(("swarm-fold", cx.id, x.n)),
            p,
        )
        .clicked()
        {
            out.fold_toggle = Some(x.n);
        }
        return;
    }
    let parsed_narrator = cx.parsed_views.get(&x.n).and_then(Option::as_ref);
    if row.head {
        let mid = y + cx.d.head / 2.0 + 2.0;
        let plate = Rect::from_center_size(
            pos2(origin.x + 12.0, mid),
            Vec2::splat((cx.d.head - 8.0).min(22.0)),
        );
        let member = (!note).then(|| cx.e.roster.get(&x.from)).flatten();
        let (who, role) = if note {
            ("Slim Desktop".to_string(), "aviso do app")
        } else {
            (
                format!("@{}", x.from),
                member.map_or("", |m| role_label(m.spec.role)),
            )
        };
        if note {
            rect_fill(pt, plate, theme::RADIUS_S, p.hover);
            paint_icon(pt, plate.center(), "ⓘ", 13.0, p.text3);
        } else {
            let st_dot = cx.states.get(&x.from).copied().filter(|s| {
                matches!(
                    s,
                    State::Working | State::NeedsYou | State::Stuck | State::Removed
                )
            });
            paint_plate(pt, plate, &x.from, p, st_dot, p.sidebar);
            if st_dot == Some(State::Working) {
                paint_live_pulse(
                    ui,
                    pt,
                    plate.right_bottom() - Vec2::splat(2.5),
                    3.6,
                    state_color(State::Working, p),
                );
            }
        }
        let name = measure_text(pt, &who, theme::medium(theme::FS_UI));
        let (nx, nw) = (origin.x + GUTTER_L, name.size().x);
        if let Some(m) = member.filter(|m| m.spec.session_id > 0) {
            let nr = ui.interact(
                Rect::from_min_max(plate.min, pos2(nx + nw, plate.max.y)),
                Id::unique(("swarm-author", cx.id, x.n)),
                Sense::click(),
            );
            let hh = hover_anim(ui, &nr);
            galley_mid_y(pt, nx, mid, name, p.ink.lerp_to_gamma(p.accent, hh * 0.5));
            if hand(nr)
                .on_hover_text(format!("Abrir a conversa de @{}", x.from))
                .clicked()
            {
                acts.push(Act::Open(m.spec.session_id));
            }
        } else {
            galley_mid_y(pt, nx, mid, name, if note { p.text2 } else { p.ink });
        }
        let place = x
            .channel
            .as_ref()
            .map_or(String::new(), |c| format!("#{c} · "));
        let meta = format!(
            "{role} · {place}{}",
            store::relative_time(x.at_ms, cx.now_ms)
        );
        let mut room = rect.right() - GUTTER_R - (nx + nw + 8.0);
        let action = if note && cx.notes_open.contains(&x.n) {
            Some((
                "swarm-fold-close",
                "Recolher",
                Some("Recolher os avisos do app"),
                true,
            ))
        } else if parsed_narrator.is_some() {
            Some(("swarm-summary-go", "Ver resumo", None, false))
        } else {
            None
        };
        if let Some((tag, lbl_txt, tip, is_fold)) = action {
            let g = measure_text(pt, lbl_txt, f_cap());
            let r = Rect::from_min_size(
                pos2(rect.right() - GUTTER_R - g.size().x, mid - 9.0),
                Vec2::new(g.size().x, 18.0),
            );
            let resp = ui.interact(r, Id::unique((tag, cx.id, x.n)), Sense::click());
            if let Some(spoken) = tip {
                ax_btn(&resp, spoken);
                focus_ring(ui, &resp, r.expand(2.0), theme::RADIUS_S, p);
            }
            let hh = hover_anim(ui, &resp);
            galley_mid_y(pt, r.left(), mid, g, p.text2.lerp_to_gamma(p.ink, hh));
            if hand(resp).clicked() {
                if is_fold {
                    out.fold_toggle = Some(x.n);
                } else {
                    out.open_summary = true;
                }
            }
            room -= r.width() + 12.0;
        }
        paint_elided(
            pt,
            pos2(nx + nw + 8.0, mid + 0.5),
            &meta,
            f_cap(),
            p.text3,
            room,
        );
        y += cx.d.head;
    }
    let body_color = if note || (!cx.searching && parsed_narrator.is_some()) {
        p.text2
    } else {
        p.ink
    };
    let cached_job = if let Some(entry) = post_jobs.entries.get(&(x.n, body_color)) {
        entry.clone()
    } else {
        if post_jobs.entries.len() >= 256 {
            post_jobs.entries.clear();
        }
        let shown_text = board_display_text_from_view(x, parsed_narrator, cx.searching);
        let entry = Rc::new(post_job(
            &shown_text,
            p,
            body_color,
            cx.width - GUTTER_L - GUTTER_R,
            cx.d.line,
        ));
        post_jobs.entries.insert((x.n, body_color), entry.clone());
        entry
    };
    let g = pt.layout_job(cached_job.0.clone());
    let refs = &cached_job.1;
    let at = pos2(origin.x + GUTTER_L, y);
    let body = Rect::from_min_size(at, Vec2::new(cx.width - GUTTER_L - GUTTER_R, g.size().y));
    if let Some((n, since)) = cx.flash
        && n == x.n
    {
        let t = 1.0 - ((cx.now_s - since) / FLASH_S) as f32;
        rect_fill(
            pt,
            body.expand2(Vec2::new(6.0, 3.0)),
            theme::RADIUS_S,
            p.accent.gamma_multiply(0.14 * t),
        );
    }
    pt.galley(at, g.clone(), p.ink);
    let num = Rect::from_min_size(
        pos2(rect.right() - GUTTER_R + 8.0, y),
        Vec2::new(GUTTER_R - 8.0, 20.0),
    );
    let nr = ui.interact(
        num,
        Id::unique(("swarm-post-n", cx.id, x.n)),
        Sense::click(),
    );
    let label = format!("#{}", x.n);
    ax_btn(&nr, &format!("Copiar a referência {label}"));
    let h = hover_anim(ui, &nr);
    paint_text(
        pt,
        num.right_center(),
        Align2::RIGHT_CENTER,
        &label,
        FontId::monospace(theme::MONO_SMALL),
        p.text3.lerp_to_gamma(p.ink, h),
    );
    focus_ring(ui, &nr, num, theme::RADIUS_S, p);
    if hand(nr).on_hover_text("Copiar a referência").clicked() {
        ui.ctx().copy_text(label.clone());
        out.copied = Some("Referência copiada.");
    }
    let resp = ui.interact(body, Id::unique(("swarm-post", cx.id, x.n)), Sense::click());
    resp.widget_info(|| {
        WidgetInfo::labeled(
            egui::Role::Label,
            true,
            format!("Post {label} de {}: {}", x.from, agent::clip(&x.text, 300)),
        )
    });
    if resp.clicked() {
        match resp.interact_pointer_pos() {
            Some(pos) => {
                let c = g.cursor_from_pos(pos - at).index.0;
                if let Some((_, n)) = refs.iter().find(|(r, _)| r.contains(&c)) {
                    acts.push(Act::Jump(*n));
                }
            }
            None => acts.extend(refs.first().map(|(_, n)| Act::Jump(*n))),
        }
    }
    focus_ring(
        ui,
        &resp,
        body.expand2(Vec2::new(4.0, 2.0)),
        theme::RADIUS_S,
        p,
    );
    if !refs.is_empty()
        && let Some(pos) = resp.hover_pos()
        && refs
            .iter()
            .any(|(r, _)| r.contains(&g.cursor_from_pos(pos - at).index.0))
    {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.context_menu(|ui| {
        ui.set_width(ACTION_MENU_W);
        if menu_item(ui, p, "⧉", "Copiar o texto", "").clicked() {
            ui.ctx().copy_text(x.text.clone());
            out.copied = Some("Texto copiado.");
        }
        if menu_item(ui, p, "⧉", &format!("Copiar a referência {label}"), "").clicked() {
            ui.ctx().copy_text(label.clone());
            out.copied = Some("Referência copiada.");
        }
        if !note
            && menu_item(
                ui,
                p,
                "⌕",
                &format!("Só os posts de e para @{}", x.from),
                "",
            )
            .clicked()
        {
            acts.push(Act::Filter(x.from.clone()));
        }
    });
}

fn swarm_board_live_bar(
    ui: &mut Ui,
    id: &str,
    active_now: &[(String, u64, AgentLiveInfo)],
    p: &Palette,
    acts: &mut Vec<Act>,
) {
    ui.add_space(theme::SPACE_XS);
    let r_top = ui.cursor().min;
    ui.painter().hline(
        r_top.x..=r_top.x + ui.available_width(),
        r_top.y,
        Stroke::new(1.0, p.border),
    );
    ui.add_space(theme::SPACE_S);
    if let [(name, agent_sid, info)] = active_now {
        let row_out = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                alloc_dot_pulse(ui, LIVE_DOT, 3.0, p.ink, true, true);
                lbl_m(ui, format!("@{name}"), theme::FS_SMALL, p.ink);
                rtl(ui, |ui| {
                    if let Some(el) = &info.elapsed {
                        ui.label(tabular(ui, el, theme::FS_CAPTION, p.text3));
                    }
                    ltr(ui, |ui| {
                        lbl_t(
                            ui,
                            info.headline.as_deref().unwrap_or("Trabalhando"),
                            theme::FS_SMALL,
                            p.text2,
                        );
                    });
                });
            });
            if info.preview.is_some() {
                ui.horizontal(|ui| {
                    ui.add_space(LIVE_DOT + ui.spacing().item_spacing.x);
                    live_stream_lines(ui, None, info.preview.as_deref(), info.is_code, p);
                });
            }
        });
        let click = ui.interact(
            row_out.response.rect,
            Id::unique(("swarm-board-live", id, name)),
            Sense::click(),
        );
        if hand(click)
            .on_hover_text(format!("Acompanhar @{name}"))
            .clicked()
        {
            acts.push(Act::Open(*agent_sid));
        }
    } else {
        ui.horizontal(|ui| {
            alloc_dot_pulse(ui, LIVE_DOT, 3.0, p.ink, true, true);
            for (idx, (name, agent_sid, info)) in active_now.iter().take(3).enumerate() {
                if idx > 0 {
                    lbl(ui, "·", theme::FS_CAPTION, p.text3);
                }
                let tip = info.headline.as_deref().unwrap_or("Trabalhando");
                if text_link(ui, &format!("@{name}"), theme::FS_SMALL, p)
                    .on_hover_text(format!("{tip} — clicar abre a conversa"))
                    .clicked()
                {
                    acts.push(Act::Open(*agent_sid));
                }
            }
            if active_now.len() > 3 {
                lbl(
                    ui,
                    format!("+{}", active_now.len() - 3),
                    theme::FS_CAPTION,
                    p.text3,
                );
            }
        });
    }
}
