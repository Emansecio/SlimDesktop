use super::*;

impl App {
    pub(in crate::app) fn sidebar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.drawn.sidebar = true;
        let (bar, _) = titlebar(ui.ctx());
        let pid = self.selected_project_id();
        let has_projects = !self.store.projects.is_empty();
        let on_new = self.store.selected_session.is_none() && pid.is_some();
        const NEEDS_PROJECT: &str = "Crie um projeto primeiro: o agente trabalha na pasta dele";
        ui.horizontal(|ui| {
            ui.set_min_height(bar);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_XXS;
                if icon_button(ui, "▯", "Esconder a sidebar (⌘ B)", &p).clicked() {
                    self.store.settings.sidebar_collapsed = true;
                    self.mark_dirty();
                }
                ui.add_enabled_ui(has_projects, |ui| {
                    if icon_toggle(ui, "⌕", "Buscar (⌘ K)", &p, self.sidebar.open)
                        .on_disabled_hover_text(NEEDS_PROJECT)
                        .clicked()
                    {
                        if self.sidebar.open {
                            self.close_search();
                        } else {
                            self.sidebar.open = true;
                            self.sidebar.focus = true;
                        }
                    }
                    if icon_toggle(ui, "＋", "Nova sessão (⌘ N)", &p, on_new)
                        .on_disabled_hover_text(NEEDS_PROJECT)
                        .clicked()
                        && let Some(pid) = pid
                    {
                        self.new_session_in(pid);
                    }
                });
            });
        });
        ui.add_space(theme::SPACE_M);

        ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
        let mut allowed = self.search_shown();
        eased_collapse(
            ui,
            Id::unique("sidebar-search-reveal"),
            self.sidebar.open && has_projects,
            |ui| {
                let before = (
                    self.sidebar.query.clone(),
                    self.sidebar.filter,
                    self.sidebar.open,
                );
                self.search_field(ui, allowed.as_ref().map(HashSet::len));
                if (
                    self.sidebar.query.as_str(),
                    self.sidebar.filter,
                    self.sidebar.open,
                ) != (before.0.as_str(), before.1, before.2)
                {
                    allowed = self.search_shown();
                }
                ui.add_space(theme::SPACE_M);
            },
        );
        if !has_projects {
            if sidebar_item(ui, "▣", "Novo projeto", &p, false).clicked() {
                self.open_new_project();
            }
            ui.add_space(theme::SPACE_M);
        }

        let avail = ui.available_height() - SIDEBAR_FOOT_H;
        let out = egui::ScrollArea::vertical()
            .max_height(avail.max(80.0))
            .auto_shrink([false, false])
            .show(ui, |ui| self.sidebar_lists(ui, allowed));
        scroll_fades(ui, &out, p.sidebar);
        self.account_footer(ui, false);
    }

    /// O disco com as iniciais da conta, no tom do nome (sempre o mesmo), um degrau acima da barra.
    pub(in crate::app) fn paint_account_disc(&self, painter: &egui::Painter, c: egui::Pos2) {
        let p = &self.theme.palette;
        let tone = theme::hue(theme::tag_hue(&self.user_name), p);
        painter.circle(c, ACCOUNT_DISC_R, theme::raised_fill(p), Stroke::NONE);
        painter.circle(
            c,
            ACCOUNT_DISC_R,
            tone.gamma_multiply(0.2),
            Stroke::new(1.0, tone.gamma_multiply(0.35)),
        );
        paint_text(
            painter,
            c,
            egui::Align2::CENTER_CENTER,
            &self.user_initials,
            theme::semibold(ACCOUNT_INITIALS_FS),
            tone,
        );
    }

    fn account_footer(&mut self, ui: &mut Ui, rail: bool) {
        let p = self.theme.palette;
        let align = if rail { Align::Center } else { Align::Min };
        ui.with_layout(Layout::bottom_up(align), |ui| {
            let line_x = ui.max_rect().x_range();
            let size = if rail {
                Vec2::splat(theme::ICON_BUTTON)
            } else {
                Vec2::new(ui.available_width(), theme::ROW_H)
            };
            let (r, resp) = ui.allocate_exact_size(size, Sense::click());
            ax_btn(&resp, &format!("Conta: {}", self.user_name));
            let popup_open =
                egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let h = anim(ui, resp.id.with("hover"), resp.hovered() || popup_open);
            if h > 0.0 {
                rect_fill(
                    ui.painter(),
                    pressed(ui, &resp, r),
                    theme::ROW_RADIUS,
                    p.hover.gamma_multiply(h),
                );
            }
            let disc_c = if rail {
                r.center()
            } else {
                r.left_center() + Vec2::new(SESSION_X / 2.0, 0.0)
            };
            self.paint_account_disc(ui.painter(), disc_c);
            let mut resp = resp;
            if rail {
                resp = resp.on_hover_text(&self.user_name);
            } else {
                let short = short_name(&self.user_name);
                paint_elided(
                    ui.painter(),
                    r.left_center() + Vec2::new(SESSION_X, 0.0),
                    &short,
                    FontId::proportional(theme::FS_UI),
                    p.ink,
                    r.width() - SESSION_X - 28.0,
                );
                paint_icon(
                    ui.painter(),
                    r.right_center() - Vec2::new(14.0, 0.0),
                    "updown",
                    14.0,
                    p.text3.lerp_to_gamma(p.ink, h),
                );
                if short != self.user_name {
                    resp = resp.on_hover_text(&self.user_name);
                }
            }
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            egui::Popup::menu(&resp)
                .align(egui::RectAlign::TOP_START)
                .gap(6.0)
                .show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                    self.account_menu(ui);
                });
            let foot_y = r.top() - theme::SPACE_XS;
            let foot_x = if rail { line_x } else { r.x_range() };
            let shadow_rect = egui::Rect::from_min_max(
                egui::pos2(foot_x.min, foot_y - 10.0),
                egui::pos2(foot_x.max, foot_y),
            );
            paint_fade_quad(
                ui.painter(),
                shadow_rect,
                Color32::from_black_alpha(if p.dark { 0x2a } else { 0x0c }),
                false,
                true,
            );
            ui.painter()
                .hline(foot_x, foot_y, Stroke::new(1.0, p.border));
        });
    }

    /// O trilho da sidebar recolhida: um ponto por projeto, na ordem da sidebar (leva à sessão mais
    /// recente dele), e a conta embaixo.
    pub(in crate::app) fn sidebar_rail(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let current = self.selected_project_id();
        let dots: Vec<(u64, Color32)> = self
            .store
            .sorted_projects()
            .iter()
            .map(|pr| (pr.id, project_tone(pr, &p)))
            .collect();
        let (mut asking, mut working) = (Vec::new(), Vec::new());
        for s in self.store.sessions.iter().filter(|s| !s.archived) {
            if self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id) {
                asking.push(s.project_id);
            } else if self.busy(s.id) {
                working.push(s.project_id);
            }
        }
        ui.add_space(titlebar(ui.ctx()).0.max(theme::ICON_BUTTON) + theme::SPACE_M);
        let mut go = None;
        let list_h = (ui.available_height() - SIDEBAR_FOOT_H).max(theme::ICON_BUTTON);
        let out = egui::ScrollArea::vertical()
            .max_height(list_h)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
                    let list_top = ui.cursor().top();
                    let mut active_rel_y = None;
                    for (id, tone) in &dots {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
                        let name = || self.store.project(*id).map_or("", |pr| pr.name.as_str());
                        let is_cur = current == Some(*id);
                        if is_cur {
                            active_rel_y = Some(r.center().y - list_top);
                        }
                        ax_sel(&resp, is_cur, &format!("Projeto: {}", name()));
                        let h = hover_anim(ui, &resp);
                        let sel = anim(ui, resp.id.with("rail-sel"), is_cur);
                        let pr = pressed(ui, &resp, r);
                        if h > 0.0 && sel < 1.0 {
                            rect_fill(
                                ui.painter(),
                                pr,
                                theme::ROW_RADIUS,
                                p.hover.gamma_multiply(h * (1.0 - sel)),
                            );
                        }
                        if sel > 0.0 {
                            rect_fill(
                                ui.painter(),
                                pr,
                                theme::ROW_RADIUS,
                                p.highlight.gamma_multiply(sel),
                            );
                        }
                        let tile = egui::Rect::from_center_size(r.center(), Vec2::splat(RAIL_TILE));
                        rect_box(
                            ui.painter(),
                            tile,
                            theme::RADIUS_S,
                            tone.gamma_multiply(if is_cur { 0.28 } else { 0.16 }),
                            Stroke::new(1.0, tone.gamma_multiply(if is_cur { 0.60 } else { 0.34 })),
                        );
                        let abbr = initials(name());
                        let shown = if abbr.is_empty() { "?" } else { abbr.as_str() };
                        paint_text(
                            ui.painter(),
                            tile.center(),
                            egui::Align2::CENTER_CENTER,
                            shown,
                            theme::semibold(ACCOUNT_INITIALS_FS),
                            p.ink,
                        );
                        if asking.contains(id) {
                            let ask_t = swarm_panel::appear(
                                ui,
                                resp.id.with("ask-dot"),
                                theme::MOTION_FAST,
                            );
                            ui.painter().circle(
                                tile.right_top() + Vec2::new(-1.0, 1.0),
                                3.0 * ask_t,
                                p.warning.gamma_multiply(ask_t),
                                Stroke::new(1.5, p.sidebar.gamma_multiply(ask_t)),
                            );
                        }
                        if working.contains(id) {
                            swarm_panel::paint_live_pulse(
                                ui,
                                ui.painter(),
                                r.center(),
                                RAIL_TILE * 0.45,
                                *tone,
                            );
                        }
                        focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                        if hand(resp)
                            .on_hover_ui(|ui| drop(ui.label(name())))
                            .clicked()
                        {
                            go = Some(*id);
                        }
                    }
                    if let Some(rel_y) = active_rel_y {
                        let y = list_top
                            + ease_to(
                                ui.ctx(),
                                Id::unique("rail-active-y"),
                                rel_y,
                                theme::MOTION_MOVE,
                            );
                        let left_x = ui.max_rect().left();
                        let pill = egui::Rect::from_min_max(
                            egui::pos2(left_x + 2.0, y - 7.0),
                            egui::pos2(left_x + 4.5, y + 7.0),
                        );
                        rect_fill(ui.painter(), pill, theme::RADIUS_XXS, p.accent);
                    }
                });
            });
        scroll_fades(ui, &out, p.sidebar);
        self.account_footer(ui, true);
        if let Some(pid) = go {
            self.select_or_new_project_session(pid);
        }
    }

    fn select_or_new_project_session(&mut self, pid: u64) {
        let sid = self
            .store
            .project_sessions(pid, "", false)
            .first()
            .map(|s| s.id)
            .or_else(|| {
                self.store
                    .sessions
                    .iter()
                    .filter(|s| s.project_id == pid && !s.archived && s.pinned)
                    .max_by_key(|s| s.order_ms())
                    .map(|s| s.id)
            });
        match sid {
            Some(sid) => self.select_session(sid),
            None => self.new_session_in(pid),
        }
    }

    /// Seletor de tema (Sistema / Claro / Escuro): o mesmo em Configurações e no menu da conta.
    pub(in crate::app) fn theme_picker(&mut self, ui: &mut Ui, id: &'static str, width: f32) {
        const ALL: [ThemePref; 3] = [ThemePref::System, ThemePref::Light, ThemePref::Dark];
        let p = self.theme.palette;
        let at = ALL
            .iter()
            .position(|t| *t == self.store.settings.theme)
            .unwrap_or(0);
        if let Some(i) = segmented(ui, &p, Id::unique(id), width, &theme_items(&p), at) {
            self.store.settings.theme = ALL[i];
            self.mark_dirty();
        }
    }

    /// Menu da conta: quem está usando, Configurações, o tema (uma linha) e o Sobre.
    pub(in crate::app) fn account_menu(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        ui.multiply_opacity(self.popup_layer_fade(ui));
        menu_caption(ui, &p, &self.user_name);
        if menu_item(ui, &p, "⚙", "Configurações", "⌘,").clicked() {
            self.dlg.dialog = Some(Dialog::Settings);
        }
        providers::hairline(ui, &p);
        ui.horizontal(|ui| {
            ui.add_space(MENU_PAD - 4.0);
            self.theme_picker(ui, "tema-conta", ui.available_width() - (MENU_PAD - 4.0));
        });
        providers::hairline(ui, &p);
        if menu_item(ui, &p, "ⓘ", "Sobre o Slim Desktop", "").clicked() {
            self.dlg.settings_tab = SettingsTab::About;
            self.dlg.dialog = Some(Dialog::Settings);
        }
    }

    fn search_title_hash(title: &str) -> u64 {
        let mut h = crate::util::Fnv64::new();
        h.u64(title.len() as u64);
        h.str_fast(title);
        h.finish_u64()
    }

    #[inline]
    fn bloom_set1(mask: &mut [u64; 16], key: u64) {
        let h = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let b = ((h >> 54) as usize) & 1023;
        mask[b >> 6] |= 1u64 << (b & 63);
    }

    #[inline]
    fn bloom_set2(mask: &mut [u64; 16], key: u64) {
        let h1 = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let h2 = key.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let b1 = ((h1 >> 54) as usize) & 1023;
        let b2 = ((h2 >> 54) as usize) & 1023;
        mask[b1 >> 6] |= 1u64 << (b1 & 63);
        mask[b2 >> 6] |= 1u64 << (b2 & 63);
    }

    fn bloom_add_bytes(bytes: &[u8], mask: &mut [u64; 16]) {
        if bytes.len() < 2 {
            return;
        }
        let mut prev0 = bytes[0].to_ascii_lowercase();
        let mut prev1 = bytes[1].to_ascii_lowercase();
        Self::bloom_set1(mask, u64::from(prev0) | (u64::from(prev1) << 8));
        for &raw in &bytes[2..] {
            let b = raw.to_ascii_lowercase();
            Self::bloom_set1(mask, u64::from(prev1) | (u64::from(b) << 8));
            Self::bloom_set2(
                mask,
                0x1_0000_0000u64
                    | u64::from(prev0)
                    | (u64::from(prev1) << 8)
                    | (u64::from(b) << 16),
            );
            prev0 = prev1;
            prev1 = b;
        }
    }

    fn session_bloom(s: &store::Session) -> [u64; 16] {
        let has_fold = |t: &str| {
            !t.is_ascii()
                && (t.contains('\u{212a}') || t.contains('\u{017f}') || t.contains('\u{0130}'))
        };
        if has_fold(&s.title) {
            return [u64::MAX; 16];
        }
        let mut mask = [0u64; 16];
        Self::bloom_add_bytes(s.title.as_bytes(), &mut mask);
        for m in &s.messages {
            match m {
                store::Msg::User { text, .. } | store::Msg::Assistant { text } => {
                    if has_fold(text) {
                        return [u64::MAX; 16];
                    }
                    Self::bloom_add_bytes(text.as_bytes(), &mut mask);
                }
                _ => {}
            }
        }
        mask
    }

    fn query_bloom(q: &str) -> Option<[u64; 16]> {
        if !q.is_ascii() || q.len() < 2 {
            return None;
        }
        let mut mask = [0u64; 16];
        Self::bloom_add_bytes(q.as_bytes(), &mut mask);
        Some(mask)
    }

    fn search_hits_arc(&mut self, q: &str) -> std::sync::Arc<HashSet<u64>> {
        const K: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut sig = (self.store.sessions.len() as u64).wrapping_mul(K) ^ 0xcbf2_9ce4_8422_2325;
        for s in &self.store.sessions {
            let mix = s.id
                ^ s.rev.rotate_left(13)
                ^ (s.messages.len() as u64).rotate_left(29)
                ^ s.updated_ms.rotate_left(41)
                ^ (s.title.len() as u64).rotate_left(53);
            sig = (sig ^ mix).wrapping_mul(K);
        }
        let sessions_sig = if sig == 0 { 1 } else { sig };

        let memo_in_sync = self.sidebar.memo.0 == self.sidebar.hits_cache.0
            && (self.store.sessions.is_empty() || !self.sidebar.memo.1.is_empty());
        if memo_in_sync
            && self.sidebar.hits_cache.1 == sessions_sig
            && self.sidebar.hits_cache.0 == q
        {
            return self.sidebar.hits_cache.2.clone();
        }

        let same_query = self.sidebar.memo.0 == q;
        let prefix_narrowing = !same_query
            && !self.sidebar.memo.0.is_empty()
            && q.starts_with(self.sidebar.memo.0.as_str());
        if !same_query && !prefix_narrowing {
            self.sidebar.memo.1.clear();
        }
        self.sidebar.memo.0.clear();
        self.sidebar.memo.0.push_str(q);

        let q_bloom = Self::query_bloom(q);
        let memo = &mut self.sidebar.memo.1;
        let blooms = &mut self.sidebar.blooms;
        let mut hits = HashSet::with_capacity(if prefix_narrowing {
            memo.len().min(self.store.sessions.len())
        } else {
            0
        });
        for s in &self.store.sessions {
            let stamp = SearchStamp {
                messages: s.messages.len(),
                updated_ms: s.updated_ms,
                title_hash: Self::search_title_hash(&s.title),
            };
            let hit = match memo.get_mut(&s.id) {
                Some((was, m, _))
                    if *was == stamp && (same_query || (prefix_narrowing && m.is_none())) =>
                {
                    m.is_some()
                }
                Some((was, m, hit_idx)) if *was == stamp && prefix_narrowing => {
                    let start = hit_idx.saturating_sub(1);
                    let (nm, nidx) = store::session_match_from(s, q, start);
                    *m = nm;
                    *hit_idx = nidx;
                    m.is_some()
                }
                _ => {
                    let pass_bloom = if let Some(ref qb) = q_bloom {
                        let sb = match blooms.get(&s.id) {
                            Some((bw, mask)) if *bw == stamp => mask,
                            _ => {
                                let mask = Self::session_bloom(s);
                                &blooms.entry(s.id).insert_entry((stamp, mask)).into_mut().1
                            }
                        };
                        (0..16).all(|k| (sb[k] & qb[k]) == qb[k])
                    } else {
                        true
                    };
                    if !pass_bloom {
                        memo.insert(s.id, (stamp, None, 0));
                        false
                    } else {
                        let (m, hit_idx) = store::session_match_from(s, q, 0);
                        let hit = m.is_some();
                        memo.insert(s.id, (stamp, m, hit_idx));
                        hit
                    }
                }
            };
            if hit {
                hits.insert(s.id);
            }
        }

        let arc = std::sync::Arc::new(hits);
        self.sidebar.hits_cache.0.clear();
        self.sidebar.hits_cache.0.push_str(q);
        self.sidebar.hits_cache.1 = sessions_sig;
        self.sidebar.hits_cache.2 = arc.clone();
        arc
    }

    #[cfg(test)]
    pub(in crate::app) fn search_hits(&mut self, q: &str) -> HashSet<u64> {
        (*self.search_hits_arc(q)).clone()
    }

    /// Sessões que a busca da sidebar mostra (texto e filtro juntos); `None` sem busca nem filtro.
    pub(in crate::app) fn search_shown(&mut self) -> Option<HashSet<u64>> {
        let q = self.sidebar.query.trim().to_lowercase();
        let filter = self.sidebar.filter.filter(|_| self.sidebar.open);
        if q.is_empty() && filter.is_none() {
            return None;
        }
        let hits = (!q.is_empty()).then(|| self.search_hits_arc(&q));
        let pid = self.selected_project_id();
        let ids = self
            .store
            .sessions
            .iter()
            .filter(|s| hits.as_ref().is_none_or(|h| h.contains(&s.id)))
            .filter(|s| match filter {
                None => true,
                Some(SearchFilter::Running) => self.busy(s.id),
                Some(SearchFilter::Unread) => s.unread,
                Some(SearchFilter::Project) => Some(s.project_id) == pid,
            })
            .map(|s| s.id)
            .collect();
        Some(ids)
    }

    /// O trecho da mensagem onde a sessão bate com a busca atual (nada se bateu no título).
    pub(in crate::app) fn search_snippet(&self, id: u64) -> Option<&str> {
        if self.sidebar.query.trim().is_empty() {
            return None;
        }
        self.sidebar
            .memo
            .1
            .get(&id)
            .and_then(|(_, m, _)| m.as_ref())
            .and_then(|m| m.as_deref())
    }

    /// Busca na sidebar: a própria linha "Buscar" vira o campo, com a contagem e o "×".
    pub(in crate::app) fn search_field(&mut self, ui: &mut Ui, found: Option<usize>) {
        let p = self.theme.palette;
        let edit_id = Id::unique("sidebar-search");
        let status = found.map_or(String::new(), |n| match n {
            0 => "nada".to_string(),
            1 => "1 sessão".to_string(),
            n => format!("{n} sessões"),
        });
        let right_w = ease_to(
            ui.ctx(),
            edit_id.with("rw"),
            26.0 + found.map_or(0.0, |_| 74.0),
            theme::MOTION_FAST,
        );
        let (r, (), mut close) = search_pill(
            ui,
            &p,
            edit_id,
            &mut self.sidebar.query,
            ("Buscar nas sessões", &status),
            (None, right_w, false, true),
            |_, _| {},
        );
        if std::mem::take(&mut self.sidebar.focus) {
            r.request_focus();
        }
        if r.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            if self.sidebar.query.is_empty() {
                close = true;
            } else {
                self.sidebar.query.clear();
            }
        }
        eased_collapse(
            ui,
            Id::unique("sidebar-search-chips"),
            !self.sidebar.query.trim().is_empty() || self.sidebar.filter.is_some(),
            |ui| {
                ui.add_space(theme::SPACE_S);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(theme::SPACE_S);
                    ui.add_space(theme::SPACE_XXS);
                    for (f, label) in [
                        (SearchFilter::Running, "Rodando"),
                        (SearchFilter::Unread, "Não lidas"),
                        (SearchFilter::Project, "Deste projeto"),
                    ] {
                        let on = self.sidebar.filter == Some(f);
                        if filter_chip(ui, label, on, &p).clicked() {
                            self.sidebar.filter = if on { None } else { Some(f) };
                        }
                    }
                });
                ui.add_space(theme::SPACE_XS);
            },
        );
        if close {
            self.close_search();
        }
    }

    /// Fecha a busca da sidebar e solta o texto e o filtro, que seguiriam filtrando a lista.
    pub(in crate::app) fn close_search(&mut self) {
        self.sidebar.open = false;
        self.sidebar.query.clear();
        self.sidebar.filter = None;
    }

    pub(in crate::app) fn sidebar_lists(&mut self, ui: &mut Ui, allowed: Option<HashSet<u64>>) {
        let p = self.theme.palette;
        let q = self.sidebar.query.trim().to_lowercase();
        let now = store::now_ms();
        let searching = allowed.is_some();
        let filtered = searching && self.sidebar.filter.is_some();
        let shown = |id: u64| allowed.as_ref().is_none_or(|h| h.contains(&id));

        #[derive(Default)]
        struct ProjBucket {
            last_ms: u64,
            has_any: bool,
            count: usize,
            any_running: bool,
            any_attention: bool,
            any_unread: bool,
            session_indices: Vec<usize>,
        }
        let n_projects = self.store.projects.len();
        let proj_idx_map: Option<HashMap<u64, usize>> = (n_projects > 32).then(|| {
            self.store
                .projects
                .iter()
                .enumerate()
                .map(|(i, pr)| (pr.id, i))
                .collect()
        });
        let find_proj_idx = |pid: u64| -> Option<usize> {
            match &proj_idx_map {
                Some(map) => map.get(&pid).copied(),
                None => self.store.projects.iter().position(|pr| pr.id == pid),
            }
        };
        let mut buckets: Vec<ProjBucket> = (0..n_projects).map(|_| ProjBucket::default()).collect();
        let active_project_id = self
            .store
            .selected_session
            .and_then(|sid| self.store.session(sid))
            .map(|s| s.project_id);
        let (mut pinned, mut archived) = (Vec::new(), Vec::new());
        for (idx, s) in self.store.sessions.iter().enumerate() {
            let pi = find_proj_idx(s.project_id);
            if let Some(pi) = pi {
                let b = &mut buckets[pi];
                b.last_ms = if b.has_any {
                    b.last_ms.max(s.order_ms())
                } else {
                    s.order_ms()
                };
                b.has_any = true;
            }
            if !shown(s.id) {
                continue;
            }
            if s.archived {
                archived.push(s.id);
                continue;
            }
            if s.pinned {
                pinned.push((s.id, s.order_ms()));
                continue;
            }
            if let Some(pi) = pi {
                let b = &mut buckets[pi];
                b.count += 1;
                b.any_running |= self.busy(s.id);
                b.any_attention |= self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id);
                b.any_unread |= s.unread;
                let pr_id = self.store.projects[pi].id;
                if !self.store.projects[pi].collapsed
                    || searching
                    || is_collapse_active(ui.ctx(), Id::unique(("proj-sessions", pr_id)))
                {
                    b.session_indices.push(idx);
                }
            }
        }
        pinned.sort_by_key(|&(_, t)| std::cmp::Reverse(t));
        ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
        if !pinned.is_empty() {
            section_label(ui, "Fixadas", &p);
            for (id, _) in pinned {
                self.session_row(ui, id, now);
            }
            ui.add_space(theme::SPACE_M);
        }

        if self.store.projects.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD);
                wrap_label(
                    ui,
                    "Seus projetos e as sessões de cada um aparecem aqui.",
                    FontId::proportional(theme::FS_SMALL),
                    p.text2,
                    false,
                );
            });
            return;
        }
        self.projects_section_header(ui);

        let sort_order = self.store.settings.sort;
        let mut order: Vec<usize> = (0..n_projects).collect();
        match sort_order {
            SortOrder::Recent => order.sort_by_cached_key(|&i| {
                std::cmp::Reverse(if buckets[i].has_any {
                    buckets[i].last_ms
                } else {
                    self.store.projects[i].created_ms
                })
            }),
            SortOrder::Alphabetical => {
                order.sort_by(|&a, &b| {
                    cmp_case_insensitive(&self.store.projects[a].name, &self.store.projects[b].name)
                });
            }
            SortOrder::Manual => {}
        }
        let pointer_y = ui.input(|i| i.pointer.interact_pos()).map(|pos| pos.y);
        let mut row_rects: Vec<(u64, egui::Rect)> = Vec::with_capacity(order.len());
        for &pi in &order {
            let b = &mut buckets[pi];
            let (proj_id, proj_collapsed, proj_tone_c, proj_matches_q) = {
                let pr = &self.store.projects[pi];
                let matches = if searching && b.count == 0 && !filtered {
                    contains_case_insensitive(&pr.name, &q)
                } else {
                    true
                };
                (pr.id, pr.collapsed, project_tone(pr, &p), matches)
            };
            if searching && b.count == 0 && (filtered || !proj_matches_q) {
                continue;
            }
            let collapse_id = Id::unique(("proj-sessions", proj_id));
            let is_open = !proj_collapsed || searching;
            let has_active = active_project_id == Some(proj_id);
            let sessions = self.ordered_project_sessions(
                ui.ctx(),
                &mut b.session_indices,
                sort_order,
                is_open,
                collapse_id,
            );
            let (r, open_t) = self.project_row(
                ui,
                pi,
                is_open,
                has_active,
                (b.any_running, b.any_attention, b.any_unread, b.count),
            );
            row_rects.push((proj_id, r));
            let guide_idx = ui.painter().add(egui::Shape::Noop);
            let body_top = ui.cursor().min.y;
            eased_collapse(ui, collapse_id, is_open, |ui| {
                ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
                for id in &sessions {
                    self.session_row(ui, *id, now);
                }
                if b.count == 0 && !searching {
                    ui.add_space(theme::SPACE_XXS);
                    ui.horizontal(|ui| {
                        ui.add_space(SESSION_X);
                        if text_link(ui, "Nenhuma sessão. Começar uma", 12.5, &p).clicked() {
                            self.new_session_in(proj_id);
                        }
                    });
                }
            });
            let body_bottom = ui.cursor().min.y;
            if open_t > 0.02 && body_bottom > body_top + 6.0 {
                let guide_x = r.left() + ROW_PAD + 3.5;
                let guide_top = body_top + 2.0;
                let guide_bottom = (body_bottom - 4.0).max(guide_top);
                let guide_color = if has_active {
                    proj_tone_c.gamma_multiply(0.36 * open_t)
                } else {
                    p.border.gamma_multiply(0.85 * open_t)
                };
                ui.painter().set(
                    guide_idx,
                    egui::Shape::line_segment(
                        [
                            egui::pos2(guide_x, guide_top),
                            egui::pos2(guide_x, guide_bottom),
                        ],
                        Stroke::new(1.0, guide_color),
                    ),
                );
            }
            ui.add_space(theme::SPACE_XXS + (theme::SPACE_S - theme::SPACE_XXS) * open_t);
        }
        self.handle_project_drag(ui, &order, &row_rects, pointer_y);

        if !archived.is_empty() {
            ui.add_space(theme::SPACE_M);
            if section_toggle(
                ui,
                "Arquivadas",
                archived.len(),
                self.sidebar.show_archived,
                &p,
            )
            .clicked()
            {
                self.sidebar.show_archived = !self.sidebar.show_archived;
            }
            eased_collapse(
                ui,
                Id::unique("arquivadas"),
                self.sidebar.show_archived,
                |ui| {
                    ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
                    for id in &archived {
                        self.session_row(ui, *id, now);
                    }
                },
            );
        }
    }

    fn projects_section_header(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let (rect, resp) = section_label(ui, "Projetos", &p);
        let [sort, plus] = edge_actions(rect.right_center());
        let r_plus = ui
            .interact(plus, Id::unique("projects-plus"), Sense::click())
            .on_hover_text("Novo projeto");
        let r_sort = ui
            .interact(sort, Id::unique("projects-sort"), Sense::click())
            .on_hover_text("Ordem dos projetos");
        let sort_open =
            egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r_sort));
        let ht = anim(
            ui,
            resp.id.with("hover"),
            ui.rect_contains_pointer(rect) || sort_open,
        );
        let sort_order = self.store.settings.sort;
        let sort_glyph = SORT_CHOICES
            .iter()
            .find(|c| c.0 == sort_order)
            .map_or("☰", |c| c.1);
        let quiet = 0.45 + 0.55 * ht;
        for (k, (r, glyph, hot)) in [
            (&r_sort, sort_glyph, r_sort.hovered() || sort_open),
            (&r_plus, "＋", r_plus.hovered()),
        ]
        .into_iter()
        .enumerate()
        {
            paint_edge_glyph(
                ui,
                resp.id.with(("hdr-act", k)),
                r.rect,
                glyph,
                hot,
                p.text3,
                quiet,
                1.0,
                &p,
            );
        }
        if r_plus.clicked() {
            self.open_new_project();
        }
        action_popup(&r_sort, |ui| {
            ui.multiply_opacity(self.popup_layer_fade(ui));
            ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
            menu_caption(ui, &p, "Ordem dos projetos");
            for (order, glyph, label) in SORT_CHOICES {
                if pick_row(
                    ui,
                    &p,
                    Some((glyph, p.text2)),
                    label,
                    "",
                    order == sort_order,
                )
                .clicked()
                {
                    self.store.settings.sort = order;
                    self.mark_dirty();
                }
            }
        });
        let any_open = self.store.projects.iter().any(|pr| !pr.collapsed);
        resp.context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            if menu_item(ui, &p, "＋", "Novo projeto", "").clicked() {
                self.open_new_project();
            }
            let (g, lbl) = if any_open {
                ("⌃", "Recolher todos os projetos")
            } else {
                ("⌄", "Expandir todos os projetos")
            };
            if menu_item(ui, &p, g, lbl, "").clicked() {
                for pr in &mut self.store.projects {
                    pr.collapsed = any_open;
                }
                self.mark_dirty();
            }
        });
    }

    fn ordered_project_sessions(
        &self,
        ctx: &egui::Context,
        indices: &mut [usize],
        sort_order: SortOrder,
        is_open: bool,
        collapse_id: Id,
    ) -> Vec<u64> {
        if !is_open && !is_collapse_active(ctx, collapse_id) {
            return Vec::new();
        }
        if indices.len() > 1 {
            match sort_order {
                SortOrder::Recent | SortOrder::Manual => {
                    indices.sort_by_key(|&i| std::cmp::Reverse(self.store.sessions[i].order_ms()))
                }
                SortOrder::Alphabetical => {
                    indices.sort_by_cached_key(|&i| self.store.sessions[i].title.to_lowercase())
                }
            }
        }
        let raw: Vec<u64> = indices
            .iter()
            .map(|&idx| self.store.sessions[idx].id)
            .collect();
        let mut coord_swarms: HashMap<u64, Vec<&str>> = HashMap::new();
        let mut worker_swarm: HashMap<u64, &str> = HashMap::new();
        for &idx in indices.iter() {
            let s = &self.store.sessions[idx];
            let mut owned: Vec<&str> = s.past_swarms.iter().map(String::as_str).collect();
            if let Some(l) = s.swarm.as_ref() {
                if l.member == crate::swarm::mentions::COORDINATOR {
                    if !owned.contains(&l.id.as_str()) {
                        owned.push(l.id.as_str());
                    }
                } else {
                    worker_swarm.insert(s.id, l.id.as_str());
                }
            }
            if !owned.is_empty() {
                coord_swarms.insert(s.id, owned);
            }
        }
        if coord_swarms.is_empty() && worker_swarm.is_empty() {
            raw
        } else {
            swarm_panel::agents_under_coordinators(
                &raw,
                |id| coord_swarms.get(&id).map(Vec::as_slice).unwrap_or(&[]),
                |id| worker_swarm.get(&id).copied(),
            )
        }
    }

    fn handle_project_drag(
        &mut self,
        ui: &mut Ui,
        order: &[usize],
        row_rects: &[(u64, egui::Rect)],
        pointer_y: Option<f32>,
    ) {
        let Some(drag_id) = self.sidebar.drag_project else {
            return;
        };
        let p = self.theme.palette;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let mut drop_target: Option<(u64, bool)> = None;
        if let Some(py) = pointer_y
            && !row_rects.is_empty()
        {
            let mut line_y = row_rects.last().map_or(0.0, |(_, r)| r.bottom() + 2.0);
            let mut line_x = row_rects[0].1.x_range();
            for (k, (pid, r)) in row_rects.iter().enumerate() {
                if py < r.center().y {
                    line_y = r.top() - 2.0;
                    line_x = r.x_range();
                    drop_target = Some((*pid, false));
                    break;
                }
                if k + 1 == row_rects.len() {
                    line_x = r.x_range();
                    drop_target = Some((*pid, true));
                }
            }
            let smooth_y = ease_to(
                ui.ctx(),
                Id::unique("proj-drop-y"),
                line_y,
                theme::MOTION_FAST,
            );
            ui.painter()
                .hline(line_x, smooth_y, Stroke::new(2.0, p.accent));
            ui.painter()
                .circle_filled(egui::pos2(line_x.min + 3.0, smooth_y), 3.0, p.accent);
        }
        if !ui.input(|i| i.pointer.any_down()) {
            self.sidebar.drag_project = None;
            ui.ctx()
                .data_mut(|d| d.remove_temp::<(f32, f32, f64)>(Id::unique("proj-drop-y")));
            if let Some((anchor_id, after)) = drop_target
                && let Some((from, to)) =
                    resolve_project_drop(&self.store.projects, order, drag_id, anchor_id, after)
                && from != to
            {
                if self.store.settings.sort != SortOrder::Manual {
                    self.store.reorder_projects(order);
                    self.store.settings.sort = SortOrder::Manual;
                }
                self.store.move_project_to(drag_id, to);
                self.mark_dirty();
            }
        }
    }

    pub(in crate::app) fn project_row(
        &mut self,
        ui: &mut Ui,
        proj_index: usize,
        is_open: bool,
        has_active: bool,
        status: (bool, bool, bool, usize),
    ) -> (egui::Rect, f32) {
        let p = self.theme.palette;
        self.drawn.project_rows += 1;
        let proj_id = self.store.projects[proj_index].id;
        let tone = project_tone(&self.store.projects[proj_index], &p);
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 26.0),
            Sense::click_and_drag(),
        );
        ax_sel(&resp, is_open, &self.store.projects[proj_index].name);
        if resp.drag_started() {
            self.sidebar.drag_project = Some(proj_id);
        }
        let dragging_this = self.sidebar.drag_project == Some(proj_id);
        let hovered = ui.rect_contains_pointer(rect) && self.sidebar.drag_project.is_none();
        let menu_id = Id::unique(("proj-menu", proj_id));
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(
            ui,
            resp.id.with("hover"),
            hovered || menu_open || dragging_this,
        );
        if ht > 0.0 {
            rect_fill(
                ui.painter(),
                pressed(ui, &resp, rect),
                theme::ROW_RADIUS,
                p.hover.gamma_multiply(ht),
            );
        }
        let open_t = ease_to(
            ui.ctx(),
            Id::unique(("proj-chev", proj_id)),
            if is_open { 1.0 } else { 0.0 },
            theme::MOTION_MOVE,
        );
        let dim = if dragging_this { 0.55 } else { 1.0 };
        let emphasis = open_t.max(ht).max(if has_active { 1.0 } else { 0.0 });
        let name_color = p
            .text2
            .lerp_to_gamma(p.ink, emphasis * 0.85)
            .gamma_multiply(dim);
        let dot_c = rect.left_center() + Vec2::new(ROW_PAD + 3.5, 0.0);
        if has_active || open_t > 0.05 {
            let halo_t = if has_active { 1.0 } else { open_t * 0.6 };
            ui.painter()
                .circle_filled(dot_c, 5.5, tone.gamma_multiply(0.18 * halo_t * dim));
        }
        ui.painter()
            .circle_filled(dot_c, 3.5, tone.gamma_multiply(dim));
        let name_x = ROW_PAD + PROJECT_DOT_W;
        let name_r = paint_elided(
            ui.painter(),
            rect.left_center() + Vec2::new(name_x, 0.0),
            &self.store.projects[proj_index].name,
            theme::semibold(theme::FS_SMALL),
            name_color,
            rect.width() - name_x - 72.0,
        );
        paint_chevron(
            ui.painter(),
            name_r.right_center() + Vec2::new(9.0, 0.5),
            open_t,
            p.text3.lerp_to_gamma(p.text2, emphasis).gamma_multiply(dim),
        );
        let (any_running, any_attention, any_unread, count) = status;
        let status_fade = (1.0 - open_t) * (1.0 - ht);
        if status_fade > 0.01 {
            let mut rx = rect.right() - 12.0;
            if any_running {
                spinner(
                    ui,
                    egui::pos2(rx, rect.center().y),
                    3.6,
                    p.text2.gamma_multiply(status_fade),
                );
                rx -= 14.0;
            } else if any_attention || any_unread {
                let c = if any_attention { p.warning } else { p.info };
                ui.painter().circle_filled(
                    egui::pos2(rx, rect.center().y),
                    3.0,
                    c.gamma_multiply(status_fade),
                );
                rx -= 12.0;
            }
            if count > 0 {
                paint_text(
                    ui.painter(),
                    egui::pos2(rx, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    &count.to_string(),
                    FontId::proportional(theme::FS_CAPTION),
                    p.text3.gamma_multiply(status_fade * 0.8),
                );
            }
        }
        let [dots, plus] = edge_actions(rect.right_center());
        let (mut new_clicked, mut open_menu, mut hot) = (false, false, [false; 2]);
        if hovered {
            let r_plus = ui
                .interact(plus, Id::unique(("proj-plus", proj_id)), Sense::click())
                .on_hover_text("Nova sessão neste projeto");
            let r_dots = ui
                .interact(dots, Id::unique(("proj-dots", proj_id)), Sense::click())
                .on_hover_text("Opções do projeto");
            hot = [r_plus.hovered(), r_dots.hovered()];
            new_clicked = r_plus.clicked();
            open_menu = r_dots.clicked();
        }
        if ht > 0.0 && !dragging_this {
            for (k, (r, g)) in [(plus, "＋"), (dots, "⋯")].into_iter().enumerate() {
                paint_edge_glyph(
                    ui,
                    resp.id.with(("act", k)),
                    r,
                    g,
                    hot[k],
                    p.text2,
                    ht,
                    ht,
                    &p,
                );
            }
        }
        focus_ring(ui, &resp, rect, theme::ROW_RADIUS, &p);
        if new_clicked {
            self.new_session_in(proj_id);
        } else if resp.clicked() && !open_menu {
            if let Some(pr) = self.store.project_mut(proj_id) {
                pr.collapsed = !pr.collapsed;
            }
            self.mark_dirty();
        }
        egui::Popup::new(menu_id, ui.ctx().clone(), rect, ui.layer_id())
            .open_memory(open_menu.then_some(egui::SetOpenCommand::Toggle))
            .align(egui::RectAlign::BOTTOM_END)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                ui.set_width(ACTION_MENU_W);
                if let Some(proj) = self.store.project(proj_id).cloned() {
                    self.project_menu(ui, &proj);
                }
            });
        let hover_path = hovered.then(|| agent::short_path(&self.store.projects[proj_index].path));
        let resp = if let Some(path_tip) = hover_path {
            resp.on_hover_text(path_tip)
        } else {
            resp
        };
        resp.context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            if let Some(proj) = self.store.project(proj_id).cloned() {
                self.project_menu(ui, &proj);
            }
        });
        (rect, open_t)
    }

    /// Abre o diálogo de edição com os dados do projeto.
    pub(in crate::app) fn edit_project(&mut self, proj: &Project) {
        self.accounts.ensure_status();
        self.dlg.dialog = Some(Dialog::EditProject {
            id: proj.id,
            name: proj.name.clone(),
            path: proj.path.display().to_string(),
            agent: proj.agent,
            model: proj.model.clone(),
            provider: proj.provider.clone(),
            autonomy: proj.autonomy,
            error: String::new(),
        });
    }

    pub(in crate::app) fn project_menu(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
        ui.multiply_opacity(self.popup_layer_fade(ui));
        ui.spacing_mut().item_spacing.y = 2.0;
        if menu_item(ui, &p, "＋", "Nova sessão", "⌘N").clicked() {
            self.new_session_in(proj.id);
        }
        if menu_item(ui, &p, "⇄", "Nova sessão isolada (worktree)", "").clicked() {
            self.create_lane_session(proj.id);
        }
        if menu_item(ui, &p, "✏", "Editar projeto", "").clicked() {
            self.edit_project(proj);
        }
        if menu_item(ui, &p, "📂", "Abrir pasta no Finder", "").clicked() {
            open_in_file_manager(&proj.path);
        }
        if menu_item(ui, &p, "◫", "Abrir painel do projeto", "").clicked() {
            self.store.settings.show_workspace = true;
            self.swarm.ui.open = false;
            self.select_or_new_project_session(proj.id);
            self.switch_ws_project(proj.id);
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        let mut move_delta = None;
        if menu_item(ui, &p, "⌃", "Mover para cima", "").clicked() {
            move_delta = Some(-1);
        }
        if menu_item(ui, &p, "⌄", "Mover para baixo", "").clicked() {
            move_delta = Some(1);
        }
        if let Some(delta) = move_delta {
            if self.store.settings.sort != SortOrder::Manual {
                let order = self.store.sorted_project_order();
                self.store.reorder_projects(&order);
                self.store.settings.sort = SortOrder::Manual;
            }
            self.store.move_project(proj.id, delta);
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        if menu_danger(ui, &p, "🗑", "Remover da lista").clicked() {
            self.dlg.dialog = Some(Dialog::RemoveProject { id: proj.id });
        }
    }

    /// Linha da sessão. Uma sessão recém-criada entra crescendo; uma arquivada sai encolhendo.
    pub(in crate::app) fn session_row(&mut self, ui: &mut Ui, id: u64, now: u64) {
        let t_now = ui.input(|i| i.time);
        self.ui_time = t_now;
        let Some(sess) = self.store.session_arc(id) else {
            return;
        };
        let created = sess.created_ms;
        let reduce = self.store.settings.reduce_motion;
        let started = now.saturating_sub(self.clock0.elapsed().as_millis() as u64);
        let grow = if reduce || created < started {
            1.0
        } else {
            (now.saturating_sub(created) as f64 / 1000.0 / ROW_ANIM_S).min(1.0) as f32
        };
        let unarch_grow = if reduce {
            1.0
        } else if let Some(&since) = self.unarchived_at.get(&id) {
            let p_t = ((t_now - since) / ROW_ANIM_S).clamp(0.0, 1.0) as f32;
            if p_t >= 1.0 {
                self.unarchived_at.remove(&id);
            }
            p_t
        } else {
            1.0
        };
        let shrink = self.archiving.get(&id).map_or(1.0, |at| {
            (1.0 - (self.now_s() - at) / ROW_ANIM_S).clamp(0.0, 1.0) as f32
        });
        let f = egui::emath::easing::cubic_out(grow.min(unarch_grow)) * ease_in_out(shrink);
        if f >= 1.0 {
            self.session_row_body(ui, sess, now, 1.0);
            return;
        }
        ui.ctx().request_repaint();
        let base = session_row_h(
            self.store.settings.two_line_rows || self.search_snippet(id).is_some(),
            self.store.settings.compact_chat,
        );
        ui.scope(|ui| {
            let clip = egui::Rect::from_min_size(
                ui.cursor().min,
                Vec2::new(ui.available_width(), base * f),
            );
            ui.set_clip_rect(clip.intersect(ui.clip_rect()));
            ui.multiply_opacity(f);
            self.session_row_body(ui, sess, now, f);
        });
    }

    /// A linha lê da sessão compartilhada (título, swarm, modo) sem copiar o texto.
    pub(in crate::app) fn session_row_body(
        &mut self,
        ui: &mut Ui,
        sess: std::sync::Arc<crate::store::Session>,
        now: u64,
        scale: f32,
    ) {
        let p = self.theme.palette;
        let id = sess.id;
        let (title, at, unread, is_pinned, is_archived) = (
            sess.title.as_str(),
            sess.updated_ms,
            sess.unread,
            sess.pinned,
            sess.archived,
        );
        self.drawn.session_rows += 1;
        let selected = self.store.selected_session == Some(id);
        let snippet = self.search_snippet(id).map(str::to_owned);
        let two = self.store.settings.two_line_rows || snippet.is_some();
        let h = session_row_h(two, self.store.settings.compact_chat);
        let (alloc, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h * scale), Sense::click());
        let row = egui::Rect::from_min_size(alloc.min, Vec2::new(alloc.width(), h));
        let swarm = sess
            .swarm
            .as_ref()
            .filter(|l| self.swarm.engines.contains_key(&l.id));
        let agent = swarm
            .filter(|l| l.member != crate::swarm::mentions::COORDINATOR)
            .and_then(|l| Some(self.swarm.engines.get(&l.id)?.state(&l.member, self)));
        let spoken = || match agent {
            Some(st) => format!("{title}, {}", swarm_panel::state_label(st).to_lowercase()),
            None => title.to_owned(),
        };
        if scale >= 1.0 && !ui.is_rect_visible(row) && !resp.has_focus() {
            ax_sel(&resp, selected, &spoken());
            return;
        }
        let running = self.busy(id);
        let hovered = ui.rect_contains_pointer(row)
            && self.sidebar.drag_project.is_none()
            && !self.archiving.contains_key(&id);
        let menu_id = Id::unique(("sess-menu", id));
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(ui, resp.id.with("hover"), hovered || menu_open);
        let sel_t = anim(ui, resp.id.with("sel"), selected);
        let paint_row = pressed(ui, &resp, row);
        if ht > 0.0 && sel_t < 1.0 {
            rect_fill(
                ui.painter(),
                paint_row,
                theme::ROW_RADIUS,
                p.hover.gamma_multiply(ht * (1.0 - sel_t)),
            );
        }
        if sel_t > 0.0 {
            for mut sh in theme::raised(paint_row, theme::ROW_RADIUS, &p) {
                if sel_t < 1.0 {
                    fade_shape(&mut sh, sel_t);
                }
                ui.painter().add(sh);
            }
            if let Some(proj) = self.store.project(sess.project_id) {
                let accent = project_tone(proj, &p).gamma_multiply(0.92 * sel_t);
                let inset_y = (paint_row.height() * 0.22).clamp(6.0, 10.0);
                let cx = paint_row.left() + ROW_PAD + 3.5;
                let bar = egui::Rect::from_min_max(
                    egui::pos2(cx - 1.25, paint_row.top() + inset_y),
                    egui::pos2(cx + 1.25, paint_row.bottom() - inset_y),
                );
                rect_fill(ui.painter(), bar, theme::RADIUS_XXS, accent);
            }
        }
        let title_y = if two {
            row.top() + 12.0
        } else {
            row.center().y
        };
        let is_swarm_coord =
            agent.is_none() && swarm.is_some() && !self.coordinator_swarm_finished(id);
        let x0 = match agent {
            Some(st) => {
                ui.painter().vline(
                    row.left() + SESSION_X - 12.0,
                    row.y_range(),
                    Stroke::new(1.0, p.border),
                );
                let dot_c = egui::pos2(row.left() + SESSION_X - 1.0, title_y);
                swarm_panel::paint_state_dot(
                    ui.painter(),
                    dot_c,
                    3.6,
                    st,
                    &p,
                    Color32::TRANSPARENT,
                );
                if st == crate::swarm::engine::State::Working {
                    swarm_panel::paint_live_pulse(ui, ui.painter(), dot_c, 3.6, p.ink);
                }
                row.left() + SESSION_X + 10.0
            }
            None if is_swarm_coord => {
                paint_icon(
                    ui.painter(),
                    egui::pos2(row.left() + ROW_PAD + 3.5, title_y),
                    "swarm",
                    12.0,
                    p.text2.lerp_to_gamma(p.ink, sel_t),
                );
                row.left() + SESSION_X
            }
            None => row.left() + SESSION_X,
        };
        ax_sel(&resp, selected, &spoken());
        let color = if unread || running {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, sel_t.max(ht))
        };
        let q = self.sidebar.query.trim();
        let compact_time = (!two && !running && agent.is_none()).then(|| {
            measure_text(
                ui.painter(),
                &store::compact_relative_time(at, now),
                FontId::proportional(theme::FS_CAPTION),
            )
        });
        let dot_extra = if !two && !running && unread {
            14.0
        } else {
            0.0
        };
        let time_w = compact_time
            .as_ref()
            .map_or(0.0, |g| g.size().x + 18.0 + dot_extra);
        let hover_trail: f32 = if is_archived { 59.0 } else { 86.0 };
        let base_trail = if !two && time_w > 0.0 {
            time_w.max(26.0)
        } else {
            26.0
        };
        let target_trail = if !two && ht < 1.0 {
            hover_trail.max(time_w)
        } else {
            hover_trail
        };
        let title_trail =
            base_trail + (target_trail - base_trail) * egui::emath::easing::cubic_out(ht);
        let title_cut = paint_match(
            ui.painter(),
            egui::pos2(x0, title_y),
            title,
            q,
            FontId::proportional(theme::FS_UI),
            color,
            search_mark(&p),
            row.right() - title_trail - x0,
        );
        let ind = egui::pos2(row.right() - 14.0, title_y);
        if ht < 1.0 {
            if running {
                spinner(ui, ind, 4.0, p.text2.gamma_multiply(1.0 - ht));
            } else if let Some(g) = compact_time {
                let time_right = row.right() - 10.0;
                let gw = g.size().x;
                let at = egui::Align2::RIGHT_CENTER
                    .anchor_size(egui::pos2(time_right, title_y), g.size())
                    .min;
                ui.painter().galley(at, g, p.text3.gamma_multiply(1.0 - ht));
                if unread {
                    ui.painter().circle_filled(
                        egui::pos2(time_right - gw - 8.0, title_y),
                        3.5,
                        p.info.gamma_multiply(1.0 - ht),
                    );
                }
            } else if unread {
                ui.painter()
                    .circle_filled(ind, 3.5, p.info.gamma_multiply(1.0 - ht));
            }
        }
        let [dots, arch, pin] = edge_actions_n::<3>(egui::pos2(row.right(), title_y));
        let (arch_lbl, arch_tip) = if is_archived {
            ("Desarquivar", "Desarquivar (⌘⇧A)")
        } else {
            ("Arquivar", "Arquivar (⌘⇧A)")
        };
        let (pin_lbl, pin_tip) = if is_pinned {
            ("Desafixar", "Desafixar (⌘⇧P)")
        } else {
            ("Fixar", "Fixar (⌘⇧P)")
        };
        let acts = [
            (
                true,
                dots,
                "sess-dots",
                "Opções da sessão",
                "Opções da sessão",
                "act-dots",
                "⋯",
                false,
            ),
            (
                true,
                arch,
                "sess-arch",
                arch_lbl,
                arch_tip,
                "act-arch",
                "🗄",
                false,
            ),
            (
                !is_archived,
                pin,
                "sess-pin",
                pin_lbl,
                pin_tip,
                "act-pin",
                "📌",
                is_pinned,
            ),
        ];
        let (mut hot, mut clicked) = ([false; 3], [false; 3]);
        if hovered {
            for (k, &(on, r, key, lbl, tip, ..)) in acts.iter().enumerate() {
                if on {
                    let hr = edge_hit(ui, r, Id::unique((key, id)), lbl, tip);
                    (hot[k], clicked[k]) = (hr.hovered(), hr.clicked());
                }
            }
        }
        if ht > 0.0 {
            for (k, &(on, r, _, _, _, akey, glyph, force_hot)) in acts.iter().enumerate() {
                if on {
                    paint_edge_glyph(
                        ui,
                        resp.id.with(akey),
                        r,
                        glyph,
                        force_hot || hot[k],
                        p.text2,
                        ht,
                        ht,
                        &p,
                    );
                }
            }
        }
        let [open_menu, arch_clicked, pin_clicked] = clicked;
        focus_ring(ui, &resp, row, theme::ROW_RADIUS, &p);
        if two {
            let y = row.top() + 27.0;
            if let Some(snip) = &snippet {
                paint_match(
                    ui.painter(),
                    egui::pos2(x0, y),
                    snip,
                    q,
                    FontId::proportional(theme::FS_SMALL),
                    p.text3,
                    search_mark(&p),
                    row.right() - x0 - 30.0,
                );
            }
            let (status, status_color) = if snippet.is_some() {
                (String::new(), p.text3)
            } else if agent == Some(crate::swarm::engine::State::NeedsYou) {
                ("Precisa de você".to_string(), p.warning)
            } else if agent == Some(crate::swarm::engine::State::Stuck) {
                ("Parece travado".to_string(), p.danger)
            } else if agent == Some(crate::swarm::engine::State::Failed) {
                ("Falhou".to_string(), p.danger)
            } else if running {
                (
                    self.swarm_live_info(id)
                        .headline
                        .unwrap_or_else(|| "Trabalhando".to_string()),
                    p.text2,
                )
            } else {
                (store::relative_time(at, now), p.text3)
            };
            let mut x = x0;
            let is_code_sess = sess.autonomy_override == Some(Autonomy::Code)
                || (sess.autonomy_override.is_none()
                    && self
                        .store
                        .project(sess.project_id)
                        .is_some_and(|pr| pr.autonomy.shown_for(pr.agent) == Autonomy::Code));
            if is_code_sess && snippet.is_none() && agent.is_none() {
                paint_icon(ui.painter(), egui::pos2(x0 + 6.0, y), "code", 11.0, p.text3);
                x += 16.0;
            }
            paint_elided(
                ui.painter(),
                egui::pos2(x, y),
                &status,
                FontId::proportional(theme::FS_SMALL),
                status_color,
                row.right() - x - 30.0,
            );
        }
        let action_hot = hot.into_iter().any(|x| x);
        let resp = if title_cut && !action_hot {
            resp.on_hover_text(title)
        } else {
            resp
        };
        drop(sess);
        if pin_clicked {
            self.toggle_pin(id);
        } else if arch_clicked {
            self.toggle_archive(id);
        } else if resp.clicked() && !open_menu {
            self.select_session(id);
        }
        if open_menu || egui::Popup::is_id_open(ui.ctx(), menu_id) {
            egui::Popup::new(menu_id, ui.ctx().clone(), dots, ui.layer_id())
                .open_memory(open_menu.then_some(egui::SetOpenCommand::Toggle))
                .align(egui::RectAlign::BOTTOM_END)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    self.session_menu(ui, id);
                });
        }
        resp.context_menu(|ui| {
            ui.set_width(ACTION_MENU_W);
            self.session_menu(ui, id);
        });
    }

    pub(in crate::app) fn session_menu(&mut self, ui: &mut Ui, id: u64) {
        let p = self.theme.palette;
        let Some(s) = self.store.session(id) else {
            return;
        };
        ui.multiply_opacity(self.popup_layer_fade(ui));
        let (pinned, archived, unread, aid) =
            (s.pinned, s.archived, s.unread, s.agent_session.clone());
        ui.spacing_mut().item_spacing.y = 2.0;
        if menu_item(ui, &p, "✏", "Renomear", "⌘R").clicked() {
            self.rename_session(id);
        }
        if menu_item(
            ui,
            &p,
            "📌",
            if pinned { "Desafixar" } else { "Fixar" },
            "⌘⇧P",
        )
        .clicked()
        {
            self.toggle_pin(id);
        }
        if menu_item(
            ui,
            &p,
            "🗄",
            if archived { "Desarquivar" } else { "Arquivar" },
            "⌘⇧A",
        )
        .clicked()
        {
            self.toggle_archive(id);
        }
        let (ug, ul) = if unread {
            ("ok", "Marcar como lida")
        } else {
            ("dot-ring", "Marcar como não lida")
        };
        if menu_item(ui, &p, ug, ul, "").clicked() {
            if let Some(s) = self.store.session_mut(id) {
                s.unread = !unread;
            }
            self.mark_dirty();
        }
        if let Some(aid) = aid
            && menu_item(ui, &p, "⧉", "Copiar ID da conversa do agente", "").clicked()
        {
            ui.ctx().copy_text(aid);
            self.toast_with("ID copiado.", ToastIcon::Ok, None);
        }
        providers::hairline(ui, &p);
        if menu_danger(ui, &p, "🗑", "Excluir").clicked() {
            self.dlg.dialog = Some(Dialog::DeleteSession { id });
        }
    }

    /// Menu "…" do cabeçalho: o que se faz com a conversa aberta e com a pasta dela, e depois
    /// as mesmas opções do menu da sessão na sidebar.
    pub(in crate::app) fn conversation_menu(&mut self, ui: &mut Ui, id: u64) {
        let p = self.theme.palette;
        let Some(s) = self.store.session(id) else {
            return;
        };
        let path = self.store.project(s.project_id).map(|pr| pr.path.clone());
        ui.spacing_mut().item_spacing.y = 2.0;
        let (tokens, cost) = self.session_spend(id);
        let context = self
            .session_context_pair(Some(id), s.project_id)
            .filter(|&(_, w)| w > 0)
            .map(|(u, w)| format!("contexto {}%", context_pct(u, w)));
        let usage = [
            Some(spend_label(tokens, cost)).filter(|t| !t.is_empty()),
            context,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ");
        if !usage.is_empty() {
            menu_caption(ui, &p, &usage);
            providers::hairline(ui, &p);
        }
        if menu_item(ui, &p, "📄", "Copiar conversa em Markdown", "").clicked() {
            ui.ctx().copy_text(conversation_markdown(s));
            self.toast_with("Conversa copiada.", ToastIcon::Ok, None);
        }
        if let Some(path) = path {
            if menu_item(ui, &p, "📂", "Abrir pasta no Finder", "").clicked() {
                open_in_file_manager(&path);
            }
            if menu_item(ui, &p, "⧉", "Copiar caminho da pasta", "").clicked() {
                ui.ctx().copy_text(path.display().to_string());
                self.toast_with("Caminho copiado.", ToastIcon::Ok, None);
            }
        }
        providers::hairline(ui, &p);
        self.session_menu(ui, id);
    }

    pub(in crate::app) fn rename_session(&mut self, id: u64) {
        if let Some(title) = self.store.session(id).map(|s| s.title.clone()) {
            self.dlg.dialog = Some(Dialog::RenameSession {
                id,
                title,
                focus: true,
            });
        }
    }

    pub(in crate::app) fn toggle_pin(&mut self, id: u64) {
        if let Some(s) = self.store.session_mut(id) {
            s.pinned = !s.pinned;
            self.mark_dirty();
        }
    }

    pub(in crate::app) fn toggle_archive(&mut self, id: u64) {
        let reduce = self.store.settings.reduce_motion;
        let Some(s) = self.store.session_mut(id) else {
            return;
        };
        if s.archived {
            s.archived = false;
            if !reduce {
                self.unarchived_at.insert(id, self.ui_time);
            }
            self.mark_dirty();
            return;
        }
        if self.archiving.contains_key(&id) {
            return;
        }
        if reduce {
            s.archived = true;
            self.mark_dirty();
        } else {
            self.archiving.insert(id, self.now_s());
        }
        self.toast_with(
            "Sessão arquivada.",
            ToastIcon::Ok,
            Some(("Desfazer", ToastAction::Unarchive(id))),
        );
    }

    /// Volta o modelo do projeto e o provedor do Slim ao estado anterior.
    #[cfg(test)]
    pub(in crate::app) fn restore_model(
        &mut self,
        pid: u64,
        agent: AgentKind,
        model: String,
        provider: String,
        effort: String,
        active: Option<slim_tui::api::LoginProvider>,
    ) {
        if let Some(prev) = active
            && self.accounts.active != Some(prev)
        {
            self.accounts.use_provider(prev);
            if self.accounts.active != Some(prev) {
                self.toast_error(format!(
                    "Não consegui voltar para {}.",
                    crate::accounts::meta(prev).name
                ));
                return;
            }
        }
        if let Some(pr) = self.store.project_mut(pid) {
            pr.agent = agent;
            pr.model = model;
            pr.provider = provider;
            pr.effort = effort;
        }
        self.mark_dirty();
    }

    pub(in crate::app) fn undo_archive(&mut self, id: u64) {
        let reduce = self.store.settings.reduce_motion;
        self.archiving.remove(&id);
        if let Some(s) = self.store.session_mut(id) {
            if s.archived && !reduce {
                self.unarchived_at.insert(id, self.ui_time);
            }
            s.archived = false;
        }
        self.mark_dirty();
    }

    /// Arquiva de vez as sessões cuja linha já terminou de encolher.
    pub(in crate::app) fn finish_archiving(&mut self, now: f64) {
        if self.archiving.is_empty() {
            return;
        }
        let done: Vec<u64> = self
            .archiving
            .iter()
            .filter(|(_, at)| now - **at >= ROW_ANIM_S)
            .map(|(id, _)| *id)
            .collect();
        for id in done {
            self.archiving.remove(&id);
            if let Some(s) = self.store.session_mut(id) {
                s.archived = true;
            }
            self.mark_dirty();
        }
    }

    /// Opacidade suave de entrada para um `LayerId` específico registrado em `popup_seen`.
    pub(in crate::app) fn popup_layer_fade_id(&self, ctx: &egui::Context, lid: Id) -> f32 {
        if self.store.settings.reduce_motion {
            return 1.0;
        }
        let Some(&(since, _, _)) = self.popup_seen.get(&lid) else {
            return 0.0;
        };
        anim_progress(ctx, since, POPUP_ANIM_S)
    }

    /// Opacidade suave de entrada para qualquer popup registrado em `popup_seen` (120 ms, cubic-out).
    pub(in crate::app) fn popup_layer_fade(&self, ui: &Ui) -> f32 {
        self.popup_layer_fade_id(ui.ctx(), ui.layer_id().id)
    }

    /// Entrada dos menus flutuantes: crescem suavemente (97,2% → 100%) com leve deslizamento
    /// direcional de 5 px saindo do chip/ponto de abertura em 120 ms (cubic-out).
    pub(in crate::app) fn animate_popups(&mut self, ctx: &egui::Context) {
        if self.store.settings.reduce_motion {
            return;
        }
        let now = ctx.input(|i| i.time);
        let screen = ctx.content_rect();
        let dialog = ids::dialog();
        let layers: Vec<egui::LayerId> = ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Foreground)
                .collect()
        });
        let mut seen = HashMap::new();
        for layer in layers {
            if layer.id == dialog
                || layer.id == ids::dialog_exit()
                || self.toast_layers.contains(&layer.id)
            {
                continue;
            }
            let Some(rect) = ctx.memory(|m| m.area_rect(layer.id)) else {
                continue;
            };
            let oversized =
                rect.width() > screen.width() * 0.8 || rect.height() > screen.height() * 0.8;
            let (since, pivot, slide_y) =
                self.popup_seen.get(&layer.id).copied().unwrap_or_else(|| {
                    if layer.id == ids::composer_menu() {
                        let above = self
                            .comp
                            .rect
                            .is_none_or(|c| rect.center().y <= c.center().y);
                        return if above {
                            (now, rect.left_bottom(), 4.0)
                        } else {
                            (now, rect.left_top(), -4.0)
                        };
                    }
                    let trigger = ctx
                        .input(|i| i.pointer.interact_pos())
                        .filter(|&at| rect.distance_to_pos(at) <= 96.0);
                    let pivot = trigger.map_or(rect.center_top(), |at| rect.clamp(at));
                    let dir = match trigger {
                        Some(at) if at.y >= rect.center().y => 5.0,
                        Some(_) => -5.0,
                        None => -4.0,
                    };
                    (now, pivot, dir)
                });
            seen.insert(layer.id, (since, pivot, slide_y));
            let t = ((now - since) / POPUP_ANIM_S).min(1.0) as f32;
            if t < 1.0 {
                if !oversized {
                    let eased = egui::emath::easing::cubic_out(t);
                    let scale = 0.972 + 0.028 * eased;
                    let dy = slide_y * (1.0 - eased);
                    let tr = egui::emath::TSTransform::new(
                        pivot.to_vec2() * (1.0 - scale) + Vec2::new(0.0, dy),
                        scale,
                    );
                    ctx.transform_layer_shapes_after_rounding(layer, tr);
                }
                ctx.request_repaint();
            }
        }
        self.popup_seen = seen;
    }
}

fn edge_hit(ui: &mut Ui, rect: egui::Rect, id: Id, label: &str, tip: &str) -> egui::Response {
    let r = ui.interact(rect, id, Sense::click()).on_hover_text(tip);
    ax_btn(&r, label);
    r
}

#[allow(clippy::too_many_arguments)]
fn paint_edge_glyph(
    ui: &mut Ui,
    anim_id: Id,
    rect: egui::Rect,
    glyph: &str,
    hot: bool,
    base_col: Color32,
    alpha: f32,
    bg_alpha: f32,
    p: &Palette,
) {
    let a = anim(ui, anim_id, hot);
    if a > 0.0 {
        rect_fill(
            ui.painter(),
            rect,
            theme::RADIUS_S,
            p.border.gamma_multiply(a * bg_alpha),
        );
    }
    paint_glyph(
        ui.painter(),
        rect,
        glyph,
        base_col.lerp_to_gamma(p.ink, a).gamma_multiply(alpha),
    );
}

/// Resolve `(from, to)` na ordem visual `order` ao soltar `drag_id` antes (`after == false`)
/// ou depois (`after == true`) de `anchor_id`, compensando a remoção de `from` quando
/// `from < anchor` para que `Store::move_project_to(drag_id, to)` aterrisse no vão da linha guia.
pub(super) fn resolve_project_drop(
    projects: &[Project],
    order: &[usize],
    drag_id: u64,
    anchor_id: u64,
    after: bool,
) -> Option<(usize, usize)> {
    let from = order
        .iter()
        .position(|&pi| projects.get(pi).is_some_and(|p| p.id == drag_id))?;
    let anchor = order
        .iter()
        .position(|&pi| projects.get(pi).is_some_and(|p| p.id == anchor_id))?;
    let to = if after {
        if from <= anchor { anchor } else { anchor + 1 }
    } else if from < anchor {
        anchor - 1
    } else {
        anchor
    };
    Some((from, to))
}

/// Comparação alfabética sem diferenciar maiúsculas/minúsculas e sem alocar `String`.
pub(super) fn cmp_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().flat_map(char::to_lowercase);
    let mut ib = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ia.next(), ib.next()) {
            (Some(ca), Some(cb)) => match ca.cmp(&cb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            },
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
        }
    }
}

/// Verifica se `haystack` contém `needle_lower` (já em minúsculas) sem alocar para ASCII.
pub(super) fn contains_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.iter().zip(nb).all(|(&h, &n)| h.to_ascii_lowercase() == n));
    }
    haystack.to_lowercase().contains(needle_lower)
}
