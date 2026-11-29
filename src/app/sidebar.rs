use super::*;

impl App {
    pub(in crate::app) fn sidebar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.drawn.sidebar = true;
        let (bar, _) = titlebar(ui.ctx());
        let pid = self.selected_project_id();
        // Sem projeto não há onde abrir sessão nem o que buscar: as duas ações ficam apagadas.
        let has_projects = !self.store.projects.is_empty();
        let on_new = self.store.selected_session.is_none() && pid.is_some();
        const NEEDS_PROJECT: &str = "Crie um projeto primeiro: o agente trabalha na pasta dele";
        // As ações da sidebar dividem a faixa com os botões da janela, encostadas à direita:
        // nova sessão, buscar e esconder. A marca fica só na tela de sessão nova.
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
        let allowed = if self.sidebar.open && has_projects {
            let mut allowed = self.search_shown();
            let before_q = self.sidebar.query.clone();
            let before_f = self.sidebar.filter;
            let before_open = self.sidebar.open;
            self.search_field(ui, allowed.as_ref().map(HashSet::len));
            if self.sidebar.query != before_q
                || self.sidebar.filter != before_f
                || self.sidebar.open != before_open
            {
                allowed = self.search_shown();
            }
            ui.add_space(theme::SPACE_M);
            allowed
        } else {
            self.search_shown()
        };
        // Com projetos, criar outro é o "+" do rótulo "Projetos"; sem nenhum, é a única ação viva.
        if !has_projects {
            if sidebar_action(ui, "▣", "Novo projeto", &p, false).clicked() {
                self.open_new_project();
            }
            ui.add_space(theme::SPACE_M);
        }

        let avail = ui.available_height() - SIDEBAR_FOOT_H;
        let out = egui::ScrollArea::vertical()
            .max_height(avail.max(80.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.sidebar_lists(ui, allowed);
            });
        scroll_fades(ui, &out, p.sidebar);

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let foot = ui.horizontal(|ui| {
                // A linha da conta abre um menu (Configurações, tema, sobre) e ocupa a largura toda.
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), theme::ROW_H),
                    Sense::click(),
                );
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Conta: {}", self.user_name),
                    )
                });
                let h = anim(
                    ui,
                    resp.id.with("hover"),
                    resp.hovered()
                        || egui::Popup::is_id_open(
                            ui.ctx(),
                            egui::Popup::default_response_id(&resp),
                        ),
                );
                if h > 0.0 {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(theme::ROW_RADIUS),
                        p.hover.gamma_multiply(h),
                    );
                }
                // Duas iniciais num disco no tom do nome (sempre o mesmo), um degrau acima da barra. O disco
                // fica no meio da coluna antes do texto: o nome começa onde começam projetos e sessões.
                self.paint_account_disc(
                    ui.painter(),
                    r.left_center() + Vec2::new(SESSION_X / 2.0, 0.0),
                );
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
                focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                let resp = if short != self.user_name {
                    resp.on_hover_text(&self.user_name)
                } else {
                    resp
                };
                egui::Popup::menu(&resp)
                    .align(egui::RectAlign::TOP_START)
                    .gap(6.0)
                    .show(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        self.account_menu(ui);
                    });
            });
            ui.painter().hline(
                foot.response.rect.x_range(),
                foot.response.rect.top() - theme::SPACE_XS,
                Stroke::new(1.0, p.border),
            );
        });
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
        painter.text(
            c,
            egui::Align2::CENTER_CENTER,
            &self.user_initials,
            theme::semibold(ACCOUNT_INITIALS_FS),
            tone,
        );
    }

    /// O trilho da sidebar recolhida: um ponto por projeto, na ordem da sidebar (leva à sessão mais
    /// recente dele), e a conta embaixo. Mostrar a sidebar e a sessão nova ficam no cabeçalho.
    pub(in crate::app) fn sidebar_rail(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let current = self.selected_project_id();
        let dots: Vec<(u64, Color32)> = self
            .store
            .sorted_projects()
            .iter()
            .map(|pr| (pr.id, project_tone(pr, &p)))
            .collect();
        // Uma passada pelas sessões: os projetos com alguém pedindo você e os com agente trabalhando.
        let (mut asking, mut working) = (Vec::new(), Vec::new());
        for s in self.store.sessions.iter().filter(|s| !s.archived) {
            if self.asks.contains_key(&s.id) || self.paused.contains_key(&s.id) {
                asking.push(s.project_id);
            } else if self.busy(s.id) {
                working.push(s.project_id);
            }
        }
        // Os botões da janela ficam sobre o alto do trilho: os pontos começam abaixo deles.
        ui.add_space(titlebar(ui.ctx()).0.max(theme::ICON_BUTTON) + theme::SPACE_M);
        let mut go = None;
        let list_h = (ui.available_height() - SIDEBAR_FOOT_H).max(theme::ICON_BUTTON);
        egui::ScrollArea::vertical()
            .max_height(list_h)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
                    for (id, tone) in &dots {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
                        let name = || self.store.project(*id).map_or("", |pr| pr.name.as_str());
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                true,
                                current == Some(*id),
                                format!("Projeto: {}", name()),
                            )
                        });
                        let h = anim(ui, resp.id.with("hover"), resp.hovered());
                        if current == Some(*id) {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(theme::ROW_RADIUS),
                                p.highlight,
                            );
                        } else if h > 0.0 {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(theme::ROW_RADIUS),
                                p.hover.gamma_multiply(h),
                            );
                        }
                        ui.painter().circle_filled(r.center(), RAIL_DOT_R, *tone);
                        if asking.contains(id) {
                            ui.painter().circle(
                                r.right_top() + Vec2::new(-6.0, 6.0),
                                3.0,
                                p.warning,
                                Stroke::new(1.5, p.sidebar),
                            );
                        } else if working.contains(id) {
                            swarm_panel::paint_live_pulse(
                                ui,
                                ui.painter(),
                                r.center(),
                                RAIL_DOT_R,
                                *tone,
                            );
                        }
                        focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_ui(|ui| drop(ui.label(name())))
                            .clicked()
                        {
                            go = Some(*id);
                        }
                    }
                });
            });
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("Conta: {}", self.user_name),
                )
            });
            let h = anim(
                ui,
                resp.id.with("hover"),
                resp.hovered()
                    || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)),
            );
            if h > 0.0 {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(theme::ROW_RADIUS),
                    p.hover.gamma_multiply(h),
                );
            }
            self.paint_account_disc(ui.painter(), r.center());
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            egui::Popup::menu(&resp.on_hover_text(&self.user_name))
                .align(egui::RectAlign::TOP_START)
                .gap(6.0)
                .show(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                    self.account_menu(ui);
                });
        });
        if let Some(pid) = go {
            match self
                .store
                .project_sessions(pid, "", false)
                .first()
                .map(|s| s.id)
            {
                Some(sid) => self.select_session(sid),
                None => self.new_session_in(pid),
            }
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

    /// Sessões que batem com a busca (`q` já em minúsculas). Cada sessão só é lida de novo
    /// quando muda (mensagem nova, texto chegando, título) ou quando a busca muda.
    pub(in crate::app) fn search_hits(&mut self, q: &str) -> HashSet<u64> {
        if self.sidebar.memo.0 != q {
            self.sidebar.memo = (q.to_string(), HashMap::new());
        }
        let memo = &mut self.sidebar.memo.1;
        let mut hits = HashSet::new();
        for s in &self.store.sessions {
            let hit = match memo.get(&s.id) {
                Some((was, m))
                    if was.messages == s.messages.len()
                        && was.updated_ms == s.updated_ms
                        && was.title == s.title =>
                {
                    m.is_some()
                }
                _ => {
                    let stamp = SearchStamp {
                        messages: s.messages.len(),
                        updated_ms: s.updated_ms,
                        title: s.title.clone(),
                    };
                    let m = store::session_match(s, q);
                    let hit = m.is_some();
                    memo.insert(s.id, (stamp, m));
                    hit
                }
            };
            if hit {
                hits.insert(s.id);
            }
        }
        hits
    }

    /// Sessões que a busca da sidebar mostra (texto e filtro juntos); `None` sem busca nem filtro.
    pub(in crate::app) fn search_shown(&mut self) -> Option<HashSet<u64>> {
        let q = self.sidebar.query.trim().to_lowercase();
        let filter = self.sidebar.filter.filter(|_| self.sidebar.open);
        if q.is_empty() && filter.is_none() {
            return None;
        }
        let hits = (!q.is_empty()).then(|| self.search_hits(&q));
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
            .and_then(|(_, m)| m.as_ref())
            .and_then(|m| m.as_deref())
    }

    /// Busca na sidebar: a própria linha "Buscar" vira o campo, com a contagem e o "×".
    /// Esc limpa o texto; com o campo vazio, fecha.
    pub(in crate::app) fn search_field(&mut self, ui: &mut Ui, found: Option<usize>) {
        let p = self.theme.palette;
        let edit_id = Id::unique("sidebar-search");
        let focused = ui.memory(|m| m.has_focus(edit_id));
        let mut close = false;
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
            .stroke(Stroke::new(
                1.0,
                if focused { p.border_strong } else { p.border },
            ))
            .inner_margin(Margin {
                left: ROW_PAD as i8,
                right: 4,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                    let (ir, _) = ui.allocate_exact_size(Vec2::new(14.0, 28.0), Sense::hover());
                    paint_icon(
                        ui.painter(),
                        ir.center(),
                        "⌕",
                        14.0,
                        if focused { p.ink } else { p.text2 },
                    );
                    let right_w = 26.0 + found.map_or(0.0, |_| 74.0);
                    let r = ui.add(
                        TextEdit::singleline(&mut self.sidebar.query)
                            .id(edit_id)
                            .hint_text(RichText::new("Buscar nas sessões").color(p.text3))
                            .frame(egui::Frame::NONE)
                            .desired_width((ui.available_width() - right_w).max(60.0))
                            .min_size(Vec2::new(0.0, 28.0))
                            .font(FontId::proportional(theme::FS_UI))
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if std::mem::take(&mut self.sidebar.focus) {
                        r.request_focus();
                    }
                    if r.has_focus()
                        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
                    {
                        if self.sidebar.query.is_empty() {
                            close = true;
                        } else {
                            self.sidebar.query.clear();
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", "Fechar a busca (Esc)", &p).clicked() {
                            close = true;
                        }
                        if let Some(n) = found {
                            let text = match n {
                                0 => "nada".to_string(),
                                1 => "1 sessão".to_string(),
                                n => format!("{n} sessões"),
                            };
                            ui.label(RichText::new(text).size(theme::FS_CAPTION).color(p.text3));
                        }
                    });
                });
            });
        // Filtros: um de cada vez; clicar no que está ligado desliga. Só entram com algo digitado
        // (ou um filtro ligado): abrir a busca não empurra a lista.
        if !self.sidebar.query.trim().is_empty() || self.sidebar.filter.is_some() {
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
        }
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
        let proj_idx: HashMap<u64, usize> = self
            .store
            .projects
            .iter()
            .enumerate()
            .map(|(i, pr)| (pr.id, i))
            .collect();
        let mut buckets: Vec<ProjBucket> = (0..self.store.projects.len())
            .map(|_| ProjBucket::default())
            .collect();
        let mut pinned: Vec<(u64, u64)> = Vec::new();
        let mut archived: Vec<u64> = Vec::new();
        for (idx, s) in self.store.sessions.iter().enumerate() {
            let pi = proj_idx.get(&s.project_id).copied();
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
                if !self.store.projects[pi].collapsed || searching {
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
            // Sem projetos, a escolha da pasta fica no centro da janela (e soltar uma pasta em
            // qualquer lugar também cria o projeto): aqui só o que vai aparecer.
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD);
                ui.add(
                    egui::Label::new(
                        RichText::new("Seus projetos e as sessões de cada um aparecem aqui.")
                            .size(theme::FS_SMALL)
                            .color(p.text2),
                    )
                    .wrap(),
                );
            });
            return;
        }
        let (rect, resp) = section_label(ui, "Projetos", &p);
        // A ordem (um menu) e o "+" (novo projeto) ficam discretos à vista, nas colunas das ações
        // das linhas; o destaque total surge ao passar o mouse.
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
        for (r, glyph, hot) in [
            (&r_sort, sort_glyph, r_sort.hovered() || sort_open),
            (&r_plus, "＋", r_plus.hovered()),
        ] {
            if hot {
                ui.painter()
                    .rect_filled(r.rect, CornerRadius::same(theme::RADIUS_S), p.border);
            }
            paint_glyph(
                ui.painter(),
                r.rect,
                glyph,
                (if hot { p.ink } else { p.text3 }).gamma_multiply(quiet),
            );
        }
        if r_plus.clicked() {
            self.open_new_project();
        }
        egui::Popup::menu(&r_sort).show(|ui| {
            ui.set_width(ACTION_MENU_W);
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
            if menu_item(
                ui,
                &p,
                if any_open { "⌃" } else { "⌄" },
                if any_open {
                    "Recolher todos os projetos"
                } else {
                    "Expandir todos os projetos"
                },
                "",
            )
            .clicked()
            {
                for pr in &mut self.store.projects {
                    pr.collapsed = any_open;
                }
                self.mark_dirty();
            }
        });

        // Lida de novo: o menu acima pode ter acabado de trocar a ordem.
        let sort_order = self.store.settings.sort;
        let mut order: Vec<usize> = (0..self.store.projects.len()).collect();
        match sort_order {
            SortOrder::Recent => order.sort_by_cached_key(|&i| {
                let last = if buckets[i].has_any {
                    buckets[i].last_ms
                } else {
                    self.store.projects[i].created_ms
                };
                std::cmp::Reverse(last)
            }),
            SortOrder::Alphabetical => {
                order.sort_by_cached_key(|&i| self.store.projects[i].name.to_lowercase())
            }
            SortOrder::Manual => {}
        }
        let mut drop_slot: Option<usize> = None;
        let pointer_y = ui.input(|i| i.pointer.interact_pos()).map(|pos| pos.y);
        let mut row_rects: Vec<(u64, egui::Rect)> = Vec::with_capacity(order.len());
        for pi in order {
            let b = &mut buckets[pi];
            if searching
                && b.count == 0
                && (filtered || !self.store.projects[pi].name.to_lowercase().contains(&q))
            {
                continue;
            }
            let proj = self.store.projects[pi].clone();
            let sessions: Vec<u64> = if !proj.collapsed || searching {
                if b.session_indices.len() > 1 {
                    match sort_order {
                        SortOrder::Recent | SortOrder::Manual => b
                            .session_indices
                            .sort_by_key(|&i| std::cmp::Reverse(self.store.sessions[i].order_ms())),
                        SortOrder::Alphabetical => b
                            .session_indices
                            .sort_by_cached_key(|&i| self.store.sessions[i].title.to_lowercase()),
                    }
                }
                let raw: Vec<u64> = b
                    .session_indices
                    .iter()
                    .map(|&idx| self.store.sessions[idx].id)
                    .collect();
                // Os agentes de um swarm ficam logo abaixo do coordenador deles.
                let mut swarm_map: HashMap<u64, (String, bool)> = HashMap::new();
                for &idx in &b.session_indices {
                    let s = &self.store.sessions[idx];
                    if let Some(l) = s.swarm.as_ref() {
                        swarm_map.insert(
                            s.id,
                            (
                                l.id.clone(),
                                l.member == crate::swarm::mentions::COORDINATOR,
                            ),
                        );
                    }
                }
                if swarm_map.is_empty() {
                    raw
                } else {
                    swarm_panel::agents_under_coordinator(&raw, |id| swarm_map.get(&id).cloned())
                }
            } else {
                Vec::new()
            };
            let r = self.project_row(
                ui,
                &proj,
                (b.any_running, b.any_attention, b.any_unread, b.count),
            );
            row_rects.push((proj.id, r));
            providers::reveal(
                ui,
                Id::unique(("proj-sessions", proj.id)),
                !proj.collapsed || searching,
                |ui| {
                    ui.spacing_mut().item_spacing.y = theme::LIST_GAP;
                    for id in &sessions {
                        self.session_row(ui, *id, now);
                    }
                    if b.count == 0 && !searching {
                        ui.add_space(theme::SPACE_XXS);
                        ui.horizontal(|ui| {
                            ui.add_space(SESSION_X);
                            if text_link(ui, "Nenhuma sessão. Começar uma", 12.5, &p).clicked() {
                                self.new_session_in(proj.id);
                            }
                        });
                    }
                },
            );
            ui.add_space(if proj.collapsed && !searching {
                theme::SPACE_XXS
            } else {
                theme::SPACE_S
            });
        }
        // Reordenação manual por arraste: linha guia e aplicação ao soltar.
        if let Some(drag_id) = self.sidebar.drag_project {
            if let Some(py) = pointer_y
                && !row_rects.is_empty()
            {
                let mut target_store_idx = self.store.projects.len().saturating_sub(1);
                let mut line_y = row_rects.last().map_or(0.0, |(_, r)| r.bottom() + 2.0);
                let mut line_x = row_rects[0].1.x_range();
                for (k, (pid, r)) in row_rects.iter().enumerate() {
                    if py < r.center().y {
                        line_y = r.top() - 2.0;
                        line_x = r.x_range();
                        target_store_idx = self
                            .store
                            .projects
                            .iter()
                            .position(|p| p.id == *pid)
                            .unwrap_or(k);
                        break;
                    }
                    if k + 1 == row_rects.len() {
                        target_store_idx = self
                            .store
                            .projects
                            .iter()
                            .position(|p| p.id == *pid)
                            .unwrap_or(k);
                    }
                }
                drop_slot = Some(target_store_idx);
                ui.painter()
                    .hline(line_x, line_y, Stroke::new(2.0, p.accent));
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.sidebar.drag_project = None;
                if let Some(to) = drop_slot {
                    self.store.move_project_to(drag_id, to);
                    self.store.settings.sort = SortOrder::Manual;
                    self.mark_dirty();
                }
            }
        }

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
            providers::reveal(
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

    pub(in crate::app) fn project_row(
        &mut self,
        ui: &mut Ui,
        proj: &Project,
        status: (bool, bool, bool, usize),
    ) -> egui::Rect {
        let p = self.theme.palette;
        self.drawn.project_rows += 1;
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 24.0),
            Sense::click_and_drag(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, !proj.collapsed, &proj.name)
        });
        if resp.drag_started() {
            self.sidebar.drag_project = Some(proj.id);
        }
        let dragging_this = self.sidebar.drag_project == Some(proj.id);
        let hovered = ui.rect_contains_pointer(rect) && self.sidebar.drag_project.is_none();
        let menu_id = Id::unique(("proj-menu", proj.id));
        // Com o menu aberto a linha continua marcada: fica claro de qual projeto ele é.
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(
            ui,
            resp.id.with("hover"),
            hovered || menu_open || dragging_this,
        );
        if ht > 0.0 {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(theme::ROW_RADIUS),
                p.hover.gamma_multiply(ht),
            );
        }
        let painter = ui.painter();
        // O projeto é um título de seção: o nome, pequeno e cinza, depois de um ponto no tom do
        // projeto (o mesmo no caminho do topo), que ajuda a achá-lo de relance.
        let name_color = p.text3.lerp_to_gamma(p.text2, ht);
        painter.circle_filled(
            rect.left_center() + Vec2::new(ROW_PAD + 3.5, 0.0),
            3.5,
            project_tone(proj, &p),
        );
        let name_x = ROW_PAD + PROJECT_DOT_W;
        let name_r = paint_elided(
            painter,
            rect.left_center() + Vec2::new(name_x, 0.0),
            &proj.name,
            FontId::proportional(theme::FS_SMALL),
            name_color,
            rect.width() - name_x - 72.0,
        );
        // A seta fica sempre ao lado do nome e gira ao recolher/abrir.
        let open = anim(ui, resp.id.with("open"), !proj.collapsed);
        paint_chevron(
            painter,
            name_r.right_center() + Vec2::new(9.0, 0.5),
            open,
            name_color,
        );
        // Recolhido: mostra estado vivo (rodando / esperando / não lida / contagem) quando o mouse não está em cima.
        let (any_running, any_attention, any_unread, count) = status;
        if proj.collapsed && ht < 1.0 {
            let fade = 1.0 - ht;
            let mut rx = rect.right() - 12.0;
            if any_running {
                spinner(
                    ui,
                    egui::pos2(rx, rect.center().y),
                    3.6,
                    p.text2.gamma_multiply(fade),
                );
                rx -= 14.0;
            } else if any_attention {
                ui.painter().circle_filled(
                    egui::pos2(rx, rect.center().y),
                    3.0,
                    p.warning.gamma_multiply(fade),
                );
                rx -= 12.0;
            } else if any_unread {
                ui.painter().circle_filled(
                    egui::pos2(rx, rect.center().y),
                    3.0,
                    p.info.gamma_multiply(fade),
                );
                rx -= 12.0;
            }
            if count > 0 {
                ui.painter().text(
                    egui::pos2(rx, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    count.to_string(),
                    FontId::proportional(theme::FS_CAPTION),
                    p.text3.gamma_multiply(fade * 0.8),
                );
            }
        }

        // Ações que surgem ao passar o mouse, nas mesmas colunas do rótulo "Projetos" e das sessões:
        // o menu na borda, a nova sessão ao lado.
        let [dots, plus] = edge_actions(rect.right_center());
        let mut new_clicked = false;
        let mut open_menu = false;
        let mut hot = [false; 2];
        if hovered {
            let r_plus = ui
                .interact(plus, Id::unique(("proj-plus", proj.id)), Sense::click())
                .on_hover_text("Nova sessão neste projeto");
            let r_dots = ui
                .interact(dots, Id::unique(("proj-dots", proj.id)), Sense::click())
                .on_hover_text("Opções do projeto");
            hot = [r_plus.hovered(), r_dots.hovered()];
            new_clicked = r_plus.clicked();
            open_menu = r_dots.clicked();
        }
        if ht > 0.0 && !dragging_this {
            for (k, (r, g)) in [(plus, "＋"), (dots, "⋯")].into_iter().enumerate() {
                if hot[k] {
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(theme::RADIUS_S), p.border);
                }
                paint_glyph(
                    ui.painter(),
                    r,
                    g,
                    (if hot[k] { p.ink } else { p.text2 }).gamma_multiply(ht),
                );
            }
        }
        focus_ring(ui, &resp, rect, theme::ROW_RADIUS, &p);
        if new_clicked {
            self.new_session_in(proj.id);
        } else if resp.clicked() && !open_menu {
            if let Some(pr) = self.store.project_mut(proj.id) {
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
                self.project_menu(ui, proj);
            });
        resp.on_hover_text(agent::short_path(&proj.path))
            .context_menu(|ui| {
                ui.set_width(ACTION_MENU_W);
                self.project_menu(ui, proj);
            });
        rect
    }

    /// Abre o diálogo de edição com os dados do projeto.
    pub(in crate::app) fn edit_project(&mut self, proj: &Project) {
        self.dlg.dialog = Some(Dialog::EditProject {
            id: proj.id,
            name: proj.name.clone(),
            path: proj.path.display().to_string(),
            agent: proj.agent,
            model: proj.model.clone(),
            autonomy: proj.autonomy,
            error: String::new(),
        });
    }

    pub(in crate::app) fn project_menu(&mut self, ui: &mut Ui, proj: &Project) {
        let p = self.theme.palette;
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
            if let Some(s) = self
                .store
                .project_sessions(proj.id, "", false)
                .first()
                .map(|s| s.id)
            {
                self.select_session(s);
            }
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        if menu_item(ui, &p, "⌃", "Mover para cima", "").clicked() {
            self.store.move_project(proj.id, -1);
            self.store.settings.sort = SortOrder::Manual;
            self.mark_dirty();
        }
        if menu_item(ui, &p, "⌄", "Mover para baixo", "").clicked() {
            self.store.move_project(proj.id, 1);
            self.store.settings.sort = SortOrder::Manual;
            self.mark_dirty();
        }
        providers::hairline(ui, &p);
        if menu_danger(ui, &p, "🗑", "Remover da lista").clicked() {
            self.dlg.dialog = Some(Dialog::RemoveProject { id: proj.id });
        }
    }

    /// Linha da sessão. Uma sessão recém-criada entra crescendo; uma arquivada sai encolhendo.
    pub(in crate::app) fn session_row(&mut self, ui: &mut Ui, id: u64, now: u64) {
        // A sessão compartilhada, achada uma vez para a linha inteira.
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
        let shrink = self.archiving.get(&id).map_or(1.0, |at| {
            (1.0 - (self.now_s() - at) / ROW_ANIM_S).clamp(0.0, 1.0) as f32
        });
        let f = egui::emath::easing::cubic_out(grow) * egui::emath::easing::cubic_in_out(shrink);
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

    /// A linha lê da sessão compartilhada (título, swarm, modo) sem copiar o texto nem procurar
    /// a sessão de novo a cada pergunta.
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
        // Achada pela busca dentro de uma mensagem: a segunda linha mostra o trecho.
        let snippet = self.search_snippet(id).map(str::to_owned);
        let two = self.store.settings.two_line_rows || snippet.is_some();
        let h = session_row_h(two, self.store.settings.compact_chat);
        let (alloc, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h * scale), Sense::click());
        // Durante a animação a linha ocupa menos altura; o desenho segue no tamanho cheio, cortado.
        let row = egui::Rect::from_min_size(alloc.min, Vec2::new(alloc.width(), h));
        // Agente de swarm: recuado, com fio guia e bolinha de estado pulsante; coordenador leva ícone ◇.
        let swarm = sess
            .swarm
            .as_ref()
            .filter(|l| self.swarm.engines.contains_key(&l.id));
        let agent = swarm
            .filter(|l| l.member != crate::swarm::mentions::COORDINATOR)
            .and_then(|l| Some(self.swarm.engines.get(&l.id)?.state(&l.member, self)));
        // O leitor de tela diz o estado do agente junto do nome ("@backend, precisa de você").
        let spoken = || match agent {
            Some(st) => format!("{title}, {}", swarm_panel::state_label(st).to_lowercase()),
            None => title.to_owned(),
        };
        // Fora da área visível da lista: a linha ocupa o lugar e segue alcançável pelo teclado e
        // pelo leitor de tela, mas nada dela é medido nem pintado.
        if scale >= 1.0 && !ui.is_rect_visible(row) && !resp.has_focus() {
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected, spoken())
            });
            return;
        }
        let running = self.busy(id);
        let archiving_now = self.archiving.contains_key(&id);
        let hovered = ui.rect_contains_pointer(row)
            && self.sidebar.drag_project.is_none()
            && !archiving_now;
        let menu_id = Id::unique(("sess-menu", id));
        // Com o menu aberto a linha continua marcada: fica claro de qual sessão ele é.
        let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id) || resp.context_menu_opened();
        let ht = anim(ui, resp.id.with("hover"), hovered || menu_open);
        let sel_t = anim(ui, resp.id.with("sel"), selected);
        // A escolhida sobe um degrau suavemente (sombra e fio de luz); o mouse só clareia o fundo.
        if ht > 0.0 && sel_t < 1.0 {
            ui.painter().rect_filled(
                row,
                CornerRadius::same(theme::ROW_RADIUS),
                p.hover.gamma_multiply(ht * (1.0 - sel_t)),
            );
        }
        if sel_t > 0.0 {
            for mut sh in theme::raised(row, theme::ROW_RADIUS, &p) {
                if sel_t < 1.0 {
                    fade_shape(&mut sh, sel_t);
                }
                ui.painter().add(sh);
            }
        }
        let title_y = if two {
            row.top() + 12.0
        } else {
            row.center().y
        };
        let is_swarm_coord = agent.is_none() && swarm.is_some();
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
                    "◇",
                    12.0,
                    if selected { p.ink } else { p.text2 },
                );
                row.left() + SESSION_X
            }
            None => row.left() + SESSION_X,
        };
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, selected, spoken())
        });
        let color = if selected || unread || running {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, ht)
        };
        let q = self.sidebar.query.trim();
        // O tempo compacto é medido uma vez: o mesmo texto já montado dá a largura e é pintado.
        // Agente de swarm fica sem hora: o ponto de estado já diz o que ele faz, e "agora" se repetia.
        let compact_time = (!two && !running && !unread && agent.is_none()).then(|| {
            ui.painter().layout_no_wrap(
                store::compact_relative_time(at, now),
                FontId::proportional(theme::FS_CAPTION),
                Color32::PLACEHOLDER,
            )
        });
        let time_w = compact_time.as_ref().map_or(0.0, |g| g.size().x + 12.0);
        let hover_trail: f32 = if is_archived { 54.0 } else { 78.0 };
        let title_trail = if ht > 0.0 {
            if !two && ht < 1.0 {
                hover_trail.max(time_w)
            } else {
                hover_trail
            }
        } else if !two && time_w > 0.0 {
            time_w.max(26.0)
        } else {
            26.0
        };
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
        // À direita: trabalhando / não lida / tempo compacto (1 linha). Ao passar o mouse dá lugar às ações rápidas.
        let ind = egui::pos2(row.right() - 14.0, title_y);
        if ht < 1.0 {
            if running {
                spinner(ui, ind, 4.0, p.text2.gamma_multiply(1.0 - ht));
            } else if unread {
                ui.painter()
                    .circle_filled(ind, 3.5, p.info.gamma_multiply(1.0 - ht));
            } else if let Some(g) = compact_time {
                let at = egui::Align2::RIGHT_CENTER
                    .anchor_size(egui::pos2(row.right() - 10.0, title_y), g.size())
                    .min;
                ui.painter().galley(at, g, p.text3.gamma_multiply(1.0 - ht));
            }
        }
        let [dots, arch, pin] = edge_actions_n::<3>(egui::pos2(row.right(), title_y));
        let mut open_menu = false;
        let mut arch_clicked = false;
        let mut pin_clicked = false;
        let mut dots_hot = false;
        let mut arch_hot = false;
        let mut pin_hot = false;
        if hovered {
            let r_dots = ui
                .interact(dots, Id::unique(("sess-dots", id)), Sense::click())
                .on_hover_text("Opções da sessão");
            r_dots.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Opções da sessão")
            });
            dots_hot = r_dots.hovered();
            open_menu = r_dots.clicked();

            let arch_label = if is_archived {
                "Desarquivar"
            } else {
                "Arquivar"
            };
            let arch_tip = if is_archived {
                "Desarquivar (⌘⇧A)"
            } else {
                "Arquivar (⌘⇧A)"
            };
            let r_arch = ui
                .interact(arch, Id::unique(("sess-arch", id)), Sense::click())
                .on_hover_text(arch_tip);
            r_arch.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, arch_label));
            arch_hot = r_arch.hovered();
            arch_clicked = r_arch.clicked();

            if !is_archived {
                let pin_label = if is_pinned { "Desafixar" } else { "Fixar" };
                let pin_tip = if is_pinned {
                    "Desafixar (⌘⇧P)"
                } else {
                    "Fixar (⌘⇧P)"
                };
                let r_pin = ui
                    .interact(pin, Id::unique(("sess-pin", id)), Sense::click())
                    .on_hover_text(pin_tip);
                r_pin.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, pin_label)
                });
                pin_hot = r_pin.hovered();
                pin_clicked = r_pin.clicked();
            }
        }
        if ht > 0.0 {
            if dots_hot {
                ui.painter()
                    .rect_filled(dots, CornerRadius::same(theme::RADIUS_S), p.border);
            }
            paint_glyph(
                ui.painter(),
                dots,
                "⋯",
                (if dots_hot { p.ink } else { p.text2 }).gamma_multiply(ht),
            );
            if arch_hot {
                ui.painter()
                    .rect_filled(arch, CornerRadius::same(theme::RADIUS_S), p.border);
            }
            paint_glyph(
                ui.painter(),
                arch,
                "🗄",
                (if arch_hot { p.ink } else { p.text2 }).gamma_multiply(ht),
            );
            if !is_archived {
                if pin_hot {
                    ui.painter()
                        .rect_filled(pin, CornerRadius::same(theme::RADIUS_S), p.border);
                }
                paint_glyph(
                    ui.painter(),
                    pin,
                    "📌",
                    (if pin_hot || is_pinned { p.ink } else { p.text2 }).gamma_multiply(ht),
                );
            }
        }
        focus_ring(ui, &resp, row, theme::ROW_RADIUS, &p);
        if two {
            let y = row.top() + 27.0;
            // Trabalhando: o que o agente faz agora ("Editando app.rs"), quando dá para dizer.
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
                let live = self.swarm_live_info(id);
                let label = live.headline.unwrap_or_else(|| "Trabalhando".to_string());
                (label, p.text2)
            } else {
                (store::relative_time(at, now), p.text3)
            };
            // Ícone discreto apenas para Code Mode.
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
        // O título inteiro só vira dica quando não coube na linha e o ponteiro não está numa ação.
        let action_hot = dots_hot || arch_hot || pin_hot;
        let resp = if title_cut && !action_hot {
            resp.on_hover_text(title)
        } else {
            resp
        };
        if pin_clicked {
            self.toggle_pin(id);
        } else if arch_clicked {
            self.toggle_archive(id);
        } else if resp.clicked() && !open_menu {
            self.select_session(id);
        }
        // O menu só é montado quando abre (são muitas linhas na lista).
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
        if menu_item(
            ui,
            &p,
            if unread { "ok" } else { "dot-ring" },
            if unread {
                "Marcar como lida"
            } else {
                "Marcar como não lida"
            },
            "",
        )
        .clicked()
        {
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
        // O que a sessão já gastou e quanto da janela de contexto ela ocupa (o que se souber).
        let (tokens, cost) = self.session_spend(id);
        let context = (s.context.1 > 0)
            .then(|| format!("contexto {}%", context_pct(s.context.0, s.context.1)));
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
            let md = conversation_markdown(s);
            ui.ctx().copy_text(md);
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
            self.mark_dirty();
            return;
        }
        if self.archiving.contains_key(&id) {
            return;
        }
        // A linha encolhe primeiro (finish_archiving marca como arquivada no fim); com animações
        // reduzidas, arquiva na hora.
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

    /// Desfaz o arquivamento, mesmo se a linha ainda estiver encolhendo.
    /// "Desfazer" do aviso de troca de provedor: o Slim volta ao provedor de antes e o projeto
    /// ao modelo de antes. Se o provedor não voltar, o projeto fica como está (senão o modelo
    /// iria para o provedor errado).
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
        self.archiving.remove(&id);
        if let Some(s) = self.store.session_mut(id) {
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

    /// Entrada dos menus flutuantes: crescem suavemente (97,2% → 100%) com leve deslizamento
    /// direcional de 5 px saindo do chip/ponto de abertura em 160 ms (cubic-out).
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
            // Fundos de tela cheia (o escurecido dos diálogos) não animam.
            if rect.width() > screen.width() * 0.8 || rect.height() > screen.height() * 0.8 {
                continue;
            }
            // O menu cresce a partir da borda mais perto do clique e desliza suavemente na direção em que abriu.
            // Para o menu de "/" e "@" (aberto pelo teclado no campo), ancora sempre na borda colada ao campo.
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
                    let trigger = ctx.input(|i| i.pointer.interact_pos());
                    let pivot = trigger.map_or(rect.center_bottom(), |at| rect.clamp(at));
                    // Se o clique está abaixo do centro do popup (ex.: chips do composer no rodapé), o menu sobe (+5 → 0).
                    let dir = match trigger {
                        Some(at) if at.y >= rect.center().y => 5.0,
                        _ => -5.0,
                    };
                    (now, pivot, dir)
                });
            seen.insert(layer.id, (since, pivot, slide_y));
            let t = ((now - since) / POPUP_ANIM_S).min(1.0) as f32;
            if t < 1.0 {
                let eased = egui::emath::easing::cubic_out(t);
                let scale = 0.972 + 0.028 * eased;
                let dy = slide_y * (1.0 - eased);
                let tr = egui::emath::TSTransform::new(
                    pivot.to_vec2() * (1.0 - scale) + Vec2::new(0.0, dy),
                    scale,
                );
                ctx.transform_layer_shapes_after_rounding(layer, tr);
                ctx.request_repaint();
            }
        }
        self.popup_seen = seen;
    }
}
