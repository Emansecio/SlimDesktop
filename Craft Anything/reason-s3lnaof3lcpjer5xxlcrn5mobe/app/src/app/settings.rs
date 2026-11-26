use super::*;

impl App {
    pub(in crate::app) fn settings_page(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        match self.dlg.settings_tab {
            SettingsTab::General => self.settings_general(ui),
            SettingsTab::Backdrop => {
                page_header(
                    ui,
                    &p,
                    "Fundo",
                    "A cor, a animação ou a imagem atrás da janela.",
                    |_| {},
                );
                // Com a página aberta, o véu do diálogo abre para o fundo aparecer.
                self.backdrop.preview_active = true;
                self.settings_backdrop_card(ui);
            }
            SettingsTab::Shortcuts => settings_shortcuts(ui, &p),
            SettingsTab::Providers => self.settings_providers(ui),
            SettingsTab::Mcp => self.settings_mcp(ui),
            SettingsTab::Projects => self.settings_projects(ui),
            SettingsTab::About => {
                // O nome do app é o título da página, com a marca e a versão ao lado.
                page_header_with(
                    ui,
                    &p,
                    "Seus agentes de código, nas pastas dos seus projetos.",
                    |ui| {
                        wordmark_large(ui, &p);
                        ui.add_space(theme::SPACE_XXS);
                        providers::pill(ui, concat!("v", env!("CARGO_PKG_VERSION")), p.text2, 1.0);
                    },
                    |_| {},
                );
                option_group(ui, |ui| {
                    info_row(
                        ui,
                        &p,
                        "Plano",
                        "Tudo liberado: sem assinatura, sem limites e sem recursos bloqueados.",
                    );
                    providers::hairline(ui, &p);
                    info_row(
                        ui,
                        &p,
                        "Onde roda",
                        "Só no seu computador, nas pastas dos seus projetos. Sem VM e sem nuvem própria.",
                    );
                    providers::hairline(ui, &p);
                    info_row(
                        ui,
                        &p,
                        "Custo",
                        "O uso de IA é cobrado só pela conta do provedor que você conecta ao Slim (Anthropic, OpenAI, OpenCode, Devin e outros).",
                    );
                });
                ui.add_space(GROUP_GAP);
                settings_group(ui, &p, "Seus dados e suporte");
                let copy_id = Id::unique("suporte-copiado");
                let now = ui.input(|i| i.time);
                let copied_fresh = ui
                    .data(|d| d.get_temp::<f64>(copy_id))
                    .is_some_and(|at| now - at < 1.8);
                if copied_fresh {
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
                option_group(ui, |ui| {
                    if let Some(path) = self.save.state_path.clone() {
                        let full = agent::short_path(&path);
                        // O texto usa tudo até o botão (uma reserva fixa quebrava a descrição cedo).
                        let open = Btn::new("Abrir pasta de dados", Kind::Secondary).small();
                        let reserve = open.width(ui, &p) + 16.0;
                        setting_row(
                            ui,
                            &p,
                            "Sessões e ajustes",
                            &elide_middle(&full, 56),
                            reserve,
                            |ui| {
                                if open
                                    .show(ui, &p)
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    open_in_file_manager(path.parent().unwrap_or(&path));
                                }
                            },
                        );
                    }
                    let copy = if copied_fresh {
                        Btn::new("Copiado", Kind::Secondary)
                            .small()
                            .icon("✓", p.success)
                    } else {
                        Btn::new("Copiar", Kind::Secondary).small()
                    };
                    let reserve = copy.width(ui, &p) + 16.0;
                    setting_row(
                        ui,
                        &p,
                        "Informações para suporte",
                        "Versão, sistema e quantos projetos e sessões há. Sem conversas nem contas.",
                        reserve,
                        |ui| {
                            if copy.show(ui, &p).clicked() {
                                ui.ctx().copy_text(self.support_info());
                                ui.data_mut(|d| d.insert_temp(copy_id, now));
                            }
                        },
                    );
                });
                ui.add_space(GROUP_GAP);
                // Créditos: uma linha do cartão que abre a lista logo abaixo, no mesmo cartão.
                option_group(ui, |ui| {
                    let id = Id::unique("creditos");
                    let mut open: bool = ui.data(|d| d.get_temp(id)).unwrap_or(false);
                    ui.add_space(theme::SPACE_XS);
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), SETTING_ROW_H),
                        Sense::click(),
                    );
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            open,
                            "Créditos e licenças",
                        )
                    });
                    let h = anim(ui, resp.id.with("hover"), resp.hovered());
                    let title = ui.painter().text(
                        r.left_center() - Vec2::new(0.0, 8.0),
                        egui::Align2::LEFT_CENTER,
                        "Créditos e licenças",
                        FontId::proportional(theme::FS_UI),
                        p.ink,
                    );
                    ui.painter().text(
                        egui::pos2(title.left(), r.center().y + 9.0),
                        egui::Align2::LEFT_CENTER,
                        "Fontes, ícones e logos usados no app.",
                        FontId::proportional(theme::FS_SMALL),
                        p.text3,
                    );
                    paint_chevron(
                        ui.painter(),
                        egui::pos2(r.right() - 8.0, r.center().y),
                        anim(ui, id.with("seta"), open),
                        p.text3.lerp_to_gamma(p.ink, h),
                    );
                    focus_ring(ui, &resp, r.expand(4.0), theme::RADIUS_S, &p);
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        open = !open;
                        ui.data_mut(|d| d.insert_temp(id, open));
                        if open {
                            resp.scroll_to_me(Some(Align::Center));
                        }
                    }
                    ui.add_space(theme::SPACE_XS);
                    providers::reveal(ui, id.with("painel"), open, |ui| {
                        for (what, license) in CREDITS.iter() {
                            providers::hairline(ui, &p);
                            info_row(ui, &p, what, license);
                        }
                    });
                });
            }
        }
    }

    pub(in crate::app) fn settings_general(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let jump_id = Id::unique("geral-pular");
        let tops_id = jump_id.with("onde");
        let mut jump_to: Option<usize> = None;
        page_header(
            ui,
            &p,
            "Geral",
            "Aparência, sidebar, conversa, agente e avisos.",
            |_| {},
        );
        // As seções em links de texto; a que está à vista fica sublinhada (lida no quadro anterior).
        let area = ui
            .data(|d| d.get_temp::<egui::Rect>(settings_area_id()))
            .unwrap_or_else(|| ui.clip_rect());
        let clip = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), area.y_range());
        let tops: [f32; 6] = ui.data(|d| d.get_temp(tops_id)).unwrap_or([f32::MAX; 6]);
        let current = section_in_view(&tops, clip.top(), clip.bottom());
        let nav = ui
            .horizontal(|ui| {
                if let Some(k) = section_links(ui, &p, &GENERAL_SECTIONS, current) {
                    jump_to = Some(k);
                    ui.data_mut(|d| d.insert_temp(jump_id, k));
                }
            })
            .response
            .rect;
        ui.add_space(theme::SPACE_L);
        let want_jump = jump_to.or_else(|| ui.data_mut(|d| d.remove_temp::<usize>(jump_id)));
        let mut seen = [0.0f32; 6];
        // Ao pular, a seção para logo abaixo da barra de links presa no alto.
        let mut anchor = |ui: &mut Ui, idx: usize| {
            let r = ui
                .allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover())
                .0;
            seen[idx] = r.top();
            if want_jump == Some(idx) {
                ui.scroll_to_rect(
                    r.translate(Vec2::new(0.0, -SECTION_BAR_H)),
                    Some(Align::TOP),
                );
            }
        };
        // A primeira seção fica sem nome: ele já está logo acima, no link marcado.
        anchor(ui, 0);
        option_group(ui, |ui| {
            // Cada seletor do tamanho do próprio texto, todos encostados na direita.
            let w = seg_fit_width(ui, &theme_items(&p));
            setting_row(
                ui,
                &p,
                "Tema",
                "Claro, escuro ou igual ao sistema.",
                w + 12.0,
                |ui| self.theme_picker(ui, "tema", w),
            );
            let scale = self.store.settings.text_scale;
            let items: Vec<(&str, Option<(&str, Color32)>)> = ["90%", "100%", "110%", "125%"]
                .iter()
                .map(|s| (*s, None))
                .collect();
            let w = seg_fit_width(ui, &items);
            setting_row(
                ui,
                &p,
                "Tamanho do texto",
                "Também muda com ⌘ + e ⌘ −.",
                w + 12.0,
                |ui| {
                    if let Some(i) = segmented(
                        ui,
                        &p,
                        Id::unique("tamanho"),
                        w,
                        &items,
                        nearest_step(scale),
                    ) {
                        self.store.settings.text_scale = ZOOM_STEPS[i];
                        self.save.dirty = true;
                    }
                },
            );
            let compact = self.store.settings.compact_chat;
            let items = [("Confortável", None), ("Compacta", None)];
            let w = seg_fit_width(ui, &items);
            setting_row(
                ui,
                &p,
                "Densidade",
                "Compacta aperta a conversa, a lista de sessões e o quadro do Swarm.",
                w + 12.0,
                |ui| {
                    if let Some(i) =
                        segmented(ui, &p, Id::unique("densidade"), w, &items, compact as usize)
                    {
                        self.store.settings.compact_chat = i == 1;
                        self.save.dirty = true;
                    }
                },
            );
            self.save.dirty |= switch_row(
                ui,
                &p,
                "Reduzir animações",
                "Tira os movimentos, o brilho do “Pensando…” e o cursor piscando.",
                &mut self.store.settings.reduce_motion,
            );
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 1);
        settings_group(ui, &p, "Sidebar");
        option_group(ui, |ui| {
            let two = self.store.settings.two_line_rows;
            let items = [("Uma linha", None), ("Duas linhas", None)];
            let w = seg_fit_width(ui, &items);
            setting_row(
                ui,
                &p,
                "Linhas da sessão",
                "Duas linhas mostram estado e hora.",
                w + 12.0,
                |ui| {
                    if let Some(i) =
                        segmented(ui, &p, Id::unique("linhas"), w, &items, two as usize)
                    {
                        self.store.settings.two_line_rows = i == 1;
                        self.save.dirty = true;
                    }
                },
            );
            let sort = self.store.settings.sort;
            let items: Vec<(&str, Option<(&str, Color32)>)> =
                SortOrder::ALL.iter().map(|s| (s.label(), None)).collect();
            let w = seg_fit_width(ui, &items);
            setting_row(
                ui,
                &p,
                "Ordem dos projetos",
                "Como os projetos aparecem na sidebar.",
                w + 12.0,
                |ui| {
                    let at = SortOrder::ALL.iter().position(|s| *s == sort).unwrap_or(0);
                    if let Some(i) = segmented(ui, &p, Id::unique("ordem"), w, &items, at) {
                        self.store.settings.sort = SortOrder::ALL[i];
                        self.save.dirty = true;
                    }
                },
            );
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 2);
        settings_group(ui, &p, "Conversa");
        option_group(ui, |ui| {
            let s = &mut self.store.settings;
            let mut changed = switch_row(
                ui,
                &p,
                "Mostrar o raciocínio",
                "Desligado, o modelo continua pensando, mas o resumo não aparece e a resposta começa mais cedo.",
                &mut s.show_thinking,
            );
            changed |= switch_row(
                ui,
                &p,
                "Anthropic Fast Mode (2× custo)",
                "Usa speed: \"fast\" em modelos Claude Opus compatíveis na API oficial (até 2,5× mais rápido na geração, com custo 2× por token).",
                &mut s.anthropic_fast,
            );
            changed |= switch_row(
                ui,
                &p,
                "Títulos automáticos",
                "Gera um título curto para a conversa após a primeira resposta.",
                &mut s.auto_titles,
            );
            changed |= switch_row(
                ui,
                &p,
                "Agrupar frases de transição",
                "Recolhe frases curtas antes das chamadas de ferramentas no bloco de passos.",
                &mut s.collapse_lead_ins,
            );
            self.save.dirty |= changed;
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 3);
        settings_group(ui, &p, "Agente");
        option_group(ui, |ui| {
            // Só os níveis que o Slim distingue: "Editar" nele roda como acesso total.
            let all = AgentKind::Slim.autonomy_choices();
            let current = self
                .store
                .settings
                .default_autonomy
                .shown_for(AgentKind::Slim);
            let items: Vec<(&str, Option<(&str, Color32)>)> = all
                .iter()
                .map(|a| (a.short(), Some(mode_icon(*a, &p))))
                .collect();
            let at = all.iter().position(|a| *a == current).unwrap_or(0);
            let w = seg_fit_width(ui, &items);
            let desc = format!(
                "{} Vale para projetos novos; cada projeto troca o seu no campo de mensagem.",
                current.hint()
            );
            setting_row(ui, &p, "Modo padrão", &desc, w + 12.0, |ui| {
                if let Some(i) = segmented(ui, &p, Id::unique("modo-padrao"), w, &items, at) {
                    self.store.settings.default_autonomy = all[i];
                    self.save.dirty = true;
                }
            });
            let s = &mut self.store.settings;
            let mut changed = switch_row(
                ui,
                &p,
                "Sessões paralelas isoladas (worktree)",
                "Cria uma cópia isolada do git automaticamente ao abrir conversas em paralelo no mesmo projeto.",
                &mut s.auto_lanes,
            );
            changed |= switch_row(
                ui,
                &p,
                "Manter o computador acordado",
                "Impede a suspensão do sistema enquanto um agente ou tarefa estiver rodando.",
                &mut s.keep_awake,
            );
            self.save.dirty |= changed;
        });
        ui.add_space(GROUP_GAP);
        anchor(ui, 4);
        settings_group(ui, &p, "Avisos");
        option_group(ui, |ui| {
            self.save.dirty |= switch_row(
                ui,
                &p,
                "Avisar quando o agente terminar",
                "Com o app em segundo plano, o ícone pula no Dock e aparece uma notificação.",
                &mut self.store.settings.notify_done,
            );
        });
        seen[5] = ui.min_rect().bottom();
        ui.data_mut(|d| d.insert_temp(tops_id, seen));
        // Rolou para além dos links: uma cópia deles fica presa no alto da área, sobre a página.
        if nav.top() < clip.top() {
            let bar =
                egui::Rect::from_min_size(clip.left_top(), Vec2::new(clip.width(), SECTION_BAR_H));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, p.raised);
            ui.painter().hline(
                bar.x_range(),
                bar.bottom() - 0.5,
                Stroke::new(1.0, p.border),
            );
            // A barra segura o clique: o que está embaixo dela na página não responde.
            ui.interact(bar, jump_id.with("barra"), Sense::click());
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            if let Some(k) = section_links(&mut row, &p, &GENERAL_SECTIONS, current) {
                ui.data_mut(|d| d.insert_temp(jump_id, k));
            }
        }
    }

    /// A página Fundo das Configurações: galeria visual escalável de presets
    /// (animados, estáticos e importados) + controles de escopo, intensidade, animação e desfoque.
    pub(in crate::app) fn settings_backdrop_card(&mut self, ui: &mut Ui) {
        use crate::backdrop::catalog::{self, BackdropCategory};
        let p = self.theme.palette;
        self.backdrop.ensure_shader_thumbs(ui, &p);

        option_group(ui, |ui| {
            let total_count = catalog::BUILTINS.len() + self.backdrop.user_wallpapers().len();
            // Filtros aparecem automaticamente quando o catálogo crescer acima de 6 itens.
            if total_count > 6 {
                let mut cats: Vec<Option<BackdropCategory>> = vec![
                    None,
                    Some(BackdropCategory::Animated),
                    Some(BackdropCategory::Minimal),
                ];
                if catalog::BUILTINS
                    .iter()
                    .any(|s| s.category == BackdropCategory::Static)
                {
                    cats.push(Some(BackdropCategory::Static));
                }
                if !self.backdrop.user_wallpapers().is_empty() {
                    cats.push(Some(BackdropCategory::Custom));
                }
                let labels: Vec<(&str, Option<(&str, Color32)>)> = cats
                    .iter()
                    .map(|c| (c.map_or("Todos", BackdropCategory::label), None))
                    .collect();
                let at = cats
                    .iter()
                    .position(|c| *c == self.backdrop.filter)
                    .unwrap_or(0);
                let w = seg_fit_width(ui, &labels).min(ui.available_width());
                if let Some(i) = segmented(ui, &p, Id::unique("fundo-filtro"), w, &labels, at) {
                    self.backdrop.filter = cats[i];
                }
                ui.add_space(theme::SPACE_L);
            } else {
                self.backdrop.filter = None;
            }

            #[derive(Clone)]
            enum Tile {
                Builtin(&'static catalog::BackdropSpec),
                User(crate::backdrop::user_store::UserWallpaper),
                Add,
            }

            let mut tiles: Vec<Tile> = Vec::new();
            for spec in catalog::BUILTINS {
                if self.backdrop.filter.is_none_or(|f| f == spec.category) {
                    tiles.push(Tile::Builtin(spec));
                }
            }
            if self
                .backdrop
                .filter
                .is_none_or(|f| f == BackdropCategory::Custom)
            {
                for u in self.backdrop.user_wallpapers().iter().cloned() {
                    tiles.push(Tile::User(u));
                }
            }
            tiles.push(Tile::Add);

            // Grade responsiva de 3 colunas (2 em telas estreitas), proporção 16:10.
            let avail = ui.available_width();
            let gap = 12.0;
            let cols = if avail >= 420.0 { 3 } else { 2 };
            let tile_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(110.0);
            let thumb_h = (tile_w * 0.60).round().clamp(72.0, 118.0);
            let label_h = 22.0;

            let selected_id = self.store.settings.backdrop.id.clone();
            let mut pick_id: Option<String> = None;
            let mut remove_id: Option<String> = None;
            let mut trigger_import = false;

            ui.add_space(theme::SPACE_XS);
            for chunk in tiles.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for tile in chunk {
                        let (full_r, resp) = ui.allocate_exact_size(
                            Vec2::new(tile_w, thumb_h + label_h),
                            Sense::click(),
                        );
                        let thumb_r =
                            egui::Rect::from_min_size(full_r.min, Vec2::new(tile_w, thumb_h));
                        let label_pos =
                            egui::pos2(full_r.center().x, thumb_r.bottom() + label_h * 0.54);
                        let hovered = resp.hovered();
                        let h = anim(ui, resp.id.with("hover"), hovered);

                        match tile {
                            Tile::Builtin(spec) => {
                                let active = selected_id == spec.id;
                                resp.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Button,
                                        true,
                                        active,
                                        spec.name,
                                    )
                                });
                                self.backdrop.paint_builtin_thumb(
                                    ui,
                                    thumb_r,
                                    theme::RADIUS_M,
                                    &p,
                                    spec,
                                );

                                let stroke = if active {
                                    Stroke::new(2.0, p.accent)
                                } else {
                                    Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h))
                                };
                                ui.painter().rect_stroke(
                                    thumb_r,
                                    CornerRadius::same(theme::RADIUS_M),
                                    stroke,
                                    egui::StrokeKind::Inside,
                                );

                                // Selo discreto nos fundos animados.
                                if spec.is_animated() {
                                    let badge = egui::Rect::from_min_size(
                                        egui::pos2(thumb_r.right() - 24.0, thumb_r.top() + 6.0),
                                        Vec2::splat(18.0),
                                    );
                                    ui.painter().rect_filled(
                                        badge,
                                        CornerRadius::same(theme::RADIUS_FULL),
                                        Color32::from_black_alpha(if p.dark { 130 } else { 85 }),
                                    );
                                    paint_glyph(
                                        ui.painter(),
                                        badge,
                                        "spark",
                                        Color32::from_rgb(0xf2, 0xf2, 0xf5),
                                    );
                                }
                                if active {
                                    let check = egui::Rect::from_min_size(
                                        egui::pos2(thumb_r.left() + 6.0, thumb_r.top() + 6.0),
                                        Vec2::splat(18.0),
                                    );
                                    ui.painter().rect_filled(
                                        check,
                                        CornerRadius::same(theme::RADIUS_FULL),
                                        p.accent,
                                    );
                                    let check_ink = if p.dark {
                                        Color32::from_rgb(0x14, 0x14, 0x16)
                                    } else {
                                        Color32::WHITE
                                    };
                                    paint_glyph(ui.painter(), check, "✓", check_ink);
                                }

                                let name_col = if active {
                                    p.ink
                                } else {
                                    p.text2.lerp_to_gamma(p.ink, h)
                                };
                                ui.painter().text(
                                    label_pos,
                                    egui::Align2::CENTER_CENTER,
                                    spec.name,
                                    FontId::proportional(theme::FS_SMALL),
                                    name_col,
                                );
                                focus_ring(ui, &resp, thumb_r, theme::RADIUS_M, &p);
                                if resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                    && !active
                                {
                                    pick_id = Some(spec.id.to_string());
                                }
                            }
                            Tile::User(item) => {
                                let active = selected_id == item.id;
                                resp.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Button,
                                        true,
                                        active,
                                        &item.name,
                                    )
                                });
                                self.backdrop.paint_user_thumb(
                                    ui,
                                    thumb_r,
                                    theme::RADIUS_M,
                                    &p,
                                    item,
                                );

                                let stroke = if active {
                                    Stroke::new(2.0, p.accent)
                                } else {
                                    Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h))
                                };
                                ui.painter().rect_stroke(
                                    thumb_r,
                                    CornerRadius::same(theme::RADIUS_M),
                                    stroke,
                                    egui::StrokeKind::Inside,
                                );

                                if active {
                                    let check = egui::Rect::from_min_size(
                                        egui::pos2(thumb_r.left() + 6.0, thumb_r.top() + 6.0),
                                        Vec2::splat(18.0),
                                    );
                                    ui.painter().rect_filled(
                                        check,
                                        CornerRadius::same(theme::RADIUS_FULL),
                                        p.accent,
                                    );
                                    let check_ink = if p.dark {
                                        Color32::from_rgb(0x14, 0x14, 0x16)
                                    } else {
                                        Color32::WHITE
                                    };
                                    paint_glyph(ui.painter(), check, "✓", check_ink);
                                }

                                // Botão "✕" para remover papel de parede importado ao passar o mouse.
                                let x_rect = egui::Rect::from_min_size(
                                    egui::pos2(thumb_r.right() - 24.0, thumb_r.top() + 6.0),
                                    Vec2::splat(18.0),
                                );
                                let pointer_over_tile = ui
                                    .input(|i| i.pointer.hover_pos())
                                    .is_some_and(|pt| full_r.contains(pt));
                                let x_resp =
                                    ui.interact(x_rect, resp.id.with("remover"), Sense::click());
                                let x_hovered = x_resp.hovered();
                                if pointer_over_tile || x_hovered {
                                    let xh = anim(ui, x_resp.id.with("hover"), x_hovered);
                                    ui.painter().rect_filled(
                                        x_rect,
                                        CornerRadius::same(theme::RADIUS_FULL),
                                        Color32::from_black_alpha((130.0 + 70.0 * xh) as u8),
                                    );
                                    paint_glyph(
                                        ui.painter(),
                                        x_rect,
                                        "✕",
                                        Color32::from_rgb(0xf2, 0xf2, 0xf5),
                                    );
                                }
                                if x_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Remover fundo")
                                    .clicked()
                                {
                                    remove_id = Some(item.id.clone());
                                }

                                let name_col = if active {
                                    p.ink
                                } else {
                                    p.text2.lerp_to_gamma(p.ink, h)
                                };
                                ui.painter().text(
                                    label_pos,
                                    egui::Align2::CENTER_CENTER,
                                    elide_chars(&item.name, 16),
                                    FontId::proportional(theme::FS_SMALL),
                                    name_col,
                                );
                                focus_ring(ui, &resp, thumb_r, theme::RADIUS_M, &p);
                                if resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                    && !x_hovered
                                    && !active
                                {
                                    pick_id = Some(item.id.clone());
                                }
                            }
                            Tile::Add => {
                                let importing = self.backdrop.is_importing();
                                let label = if importing {
                                    "Abrindo…"
                                } else {
                                    "Adicionar imagem"
                                };
                                resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, !importing, label)
                                });
                                let fill = p.highlight.gamma_multiply(0.45 + 0.35 * h);
                                ui.painter().rect_filled(
                                    thumb_r,
                                    CornerRadius::same(theme::RADIUS_M),
                                    fill,
                                );
                                let stroke =
                                    Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, h));
                                ui.painter().extend(egui::Shape::dashed_line(
                                    &rounded_rect_points(
                                        thumb_r.shrink(0.75),
                                        theme::RADIUS_M as f32,
                                    ),
                                    stroke,
                                    5.0,
                                    4.0,
                                ));
                                paint_glyph(
                                    ui.painter(),
                                    egui::Rect::from_center_size(
                                        thumb_r.center(),
                                        Vec2::splat(20.0),
                                    ),
                                    "＋",
                                    p.text2.lerp_to_gamma(p.ink, h),
                                );
                                ui.painter().text(
                                    label_pos,
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    FontId::proportional(theme::FS_SMALL),
                                    p.text2.lerp_to_gamma(p.ink, h),
                                );
                                focus_ring(ui, &resp, thumb_r, theme::RADIUS_M, &p);
                                if resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Importar PNG, JPG ou WebP do computador")
                                    .clicked()
                                    && !importing
                                {
                                    trigger_import = true;
                                }
                            }
                        }
                    }
                });
                ui.add_space(theme::SPACE_L);
            }

            if let Some(id) = pick_id {
                self.store.settings.backdrop.id = id;
                self.mark_dirty();
            }
            if let Some(id) = remove_id
                && self
                    .backdrop
                    .remove_user(&id, &mut self.store.settings.backdrop)
            {
                self.mark_dirty();
                self.toast("Fundo removido.");
            }
            if trigger_import {
                self.backdrop.start_import(ui.ctx());
            }

            // Controles de customização: mostrados quando o fundo escolhido é animado ou imagem.
            let resolved = self.backdrop.resolve(&self.store.settings.backdrop.id);
            if resolved.is_rich() {
                providers::hairline(ui, &p);
                let scope = self.store.settings.backdrop.scope;
                let items: Vec<(&str, Option<(&str, Color32)>)> = BackdropScope::ALL
                    .iter()
                    .map(|s| (s.label(), None))
                    .collect();
                let w = seg_fit_width(ui, &items);
                setting_row(
                    ui,
                    &p,
                    "Onde mostrar",
                    "Em conversas abertas um véu suave protege a leitura do texto e do código.",
                    w + 12.0,
                    |ui| {
                        let at = BackdropScope::ALL
                            .iter()
                            .position(|s| *s == scope)
                            .unwrap_or(1);
                        if let Some(i) =
                            segmented(ui, &p, Id::unique("fundo-escopo"), w, &items, at)
                        {
                            self.store.settings.backdrop.scope = BackdropScope::ALL[i];
                            self.mark_dirty();
                        }
                    },
                );

                const INTENSITY_STEPS: [f32; 3] = [0.40, 0.75, 1.0];
                let cur_i = self.store.settings.backdrop.intensity;
                let at_i = INTENSITY_STEPS
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| (cur_i - **a).abs().total_cmp(&(cur_i - **b).abs()))
                    .map_or(1, |(i, _)| i);
                let items = [("Sutil", None), ("Equilibrada", None), ("Forte", None)];
                let w = seg_fit_width(ui, &items);
                setting_row(
                    ui,
                    &p,
                    "Intensidade",
                    "Controla a presença visual do fundo em relação à cor da página.",
                    w + 12.0,
                    |ui| {
                        if let Some(i) =
                            segmented(ui, &p, Id::unique("fundo-intensidade"), w, &items, at_i)
                        {
                            self.store.settings.backdrop.intensity = INTENSITY_STEPS[i];
                            self.mark_dirty();
                        }
                    },
                );

                if resolved.is_animated() {
                    let reduce = self.store.settings.reduce_motion;
                    let on = self.store.settings.backdrop.animate && !reduce;
                    let desc = if reduce {
                        "Pausado porque “Reduzir animações” está ligado em Aparência."
                    } else {
                        "Movimento contínuo em GPU; pausa automaticamente em segundo plano."
                    };
                    setting_row(ui, &p, "Animação do fundo", desc, SWITCH_W + 12.0, |ui| {
                        ui.add_enabled_ui(!reduce, |ui| {
                            if switch(ui, &p, on, "Animação do fundo").clicked() {
                                self.store.settings.backdrop.animate =
                                    !self.store.settings.backdrop.animate;
                                self.mark_dirty();
                            }
                        });
                    });

                    if on {
                        const SPEED_STEPS: [f32; 2] = [0.5, 1.0];
                        let cur_s = self.store.settings.backdrop.speed;
                        let at_s = usize::from((cur_s - 1.0).abs() < (cur_s - 0.5).abs());
                        let items = [("Calmo", None), ("Normal", None)];
                        let w = seg_fit_width(ui, &items);
                        setting_row(
                            ui,
                            &p,
                            "Ritmo",
                            "Velocidade de respiração das ondas e da névoa.",
                            w + 12.0,
                            |ui| {
                                if let Some(i) =
                                    segmented(ui, &p, Id::unique("fundo-ritmo"), w, &items, at_s)
                                {
                                    self.store.settings.backdrop.speed = SPEED_STEPS[i];
                                    self.mark_dirty();
                                }
                            },
                        );
                    }
                }

                if resolved.is_image() {
                    let blur = self.store.settings.backdrop.blur;
                    let items: Vec<(&str, Option<(&str, Color32)>)> = BackdropBlur::ALL
                        .iter()
                        .map(|b| (b.label(), None))
                        .collect();
                    let w = seg_fit_width(ui, &items);
                    setting_row(
                        ui,
                        &p,
                        "Desfoque",
                        "Suaviza detalhes da imagem para destacar o conteúdo na frente.",
                        w + 12.0,
                        |ui| {
                            let at = BackdropBlur::ALL
                                .iter()
                                .position(|b| *b == blur)
                                .unwrap_or(0);
                            if let Some(i) =
                                segmented(ui, &p, Id::unique("fundo-desfoque"), w, &items, at)
                            {
                                self.store.settings.backdrop.blur = BackdropBlur::ALL[i];
                                self.mark_dirty();
                            }
                        },
                    );
                }
            }
        });
    }

    /// Modo do projeto (segmentos com o ponto de cada modo), nos níveis que o Slim distingue.
    pub(in crate::app) fn mode_fields(
        &mut self,
        ui: &mut Ui,
        kind: &mut AgentKind,
        autonomy: &mut Autonomy,
    ) {
        let p = self.theme.palette;
        field_label(ui, "Modo", &p);
        let choices = kind.autonomy_choices();
        let shown = autonomy.shown_for(*kind);
        let items: Vec<(&str, Option<(&str, Color32)>)> = choices
            .iter()
            .map(|a| (a.short(), Some(mode_icon(*a, &p))))
            .collect();
        let at = choices.iter().position(|a| *a == shown).unwrap_or(0);
        let width = ui.available_width();
        if let Some(i) = segmented(ui, &p, Id::unique("modo-projeto"), width, &items, at) {
            *autonomy = choices[i];
        }
        ui.add_space(theme::SPACE_XXS);
        ui.label(
            RichText::new(shown.hint())
                .size(theme::FS_SMALL)
                .color(p.text3),
        );
    }

    pub(in crate::app) fn settings_projects(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        let mut new_project = false;
        page_header(
            ui,
            &p,
            "Projetos",
            "Cada projeto é uma pasta do seu computador, com modelo e modo próprios.",
            |ui| {
                new_project = Btn::new("Novo projeto", Kind::Secondary)
                    .icon("＋", p.text2)
                    .show(ui, &p)
                    .clicked();
            },
        );
        if self.store.projects.is_empty() {
            // Lista vazia: um convite no meio, com o mesmo botão do cabeçalho.
            ui.add_space(EMPTY_STATE_TOP);
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_icon(ui.painter(), r.center(), "📁", 22.0, p.text3);
                ui.add_space(theme::SPACE_XS);
                ui.label(
                    RichText::new("Nenhum projeto ainda")
                        .font(theme::medium(theme::FS_UI))
                        .color(p.text2),
                );
                ui.label(
                    RichText::new(
                        "Escolha uma pasta do seu computador para o agente trabalhar nela.",
                    )
                    .size(theme::FS_SMALL)
                    .color(p.text2),
                );
                ui.add_space(theme::SPACE_L);
                new_project |= Btn::new("Novo projeto", Kind::Secondary)
                    .icon("＋", p.text2)
                    .show(ui, &p)
                    .clicked();
            });
        }
        if new_project {
            self.open_new_project();
        }
        if self.store.projects.is_empty() {
            return;
        }
        self.ensure_logos(ui.ctx());
        let projects: Vec<Project> = self.store.projects.clone();
        option_group(ui, |ui| {
            for (n, proj) in projects.into_iter().enumerate() {
                if n > 0 {
                    providers::hairline(ui, &p);
                }
                let count = self
                    .store
                    .sessions
                    .iter()
                    .filter(|s| s.project_id == proj.id)
                    .count();
                let sessions = plural(count, "sessão", "sessões");
                let missing = self.fs_kind(&proj.path) != FsKind::Dir;
                let shown_mode = proj.autonomy.shown_for(proj.agent).short();
                let shown_model = if proj.model.trim().is_empty() {
                    "padrão".to_string()
                } else {
                    elide_chars(proj.model.trim(), 22)
                };
                ui.add_space(theme::SPACE_XS);
                ui.horizontal(|ui| {
                    ui.set_min_height(SETTING_ROW_H);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    project_tile(ui.painter(), tile, &p);
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - PROJECT_ACTIONS_W).max(120.0));
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&proj.name).font(theme::medium(theme::FS_UI)),
                                )
                                .truncate(),
                            );
                            ui.label(
                                RichText::new(&sessions)
                                    .size(theme::FS_SMALL)
                                    .color(p.text3),
                            );
                            if missing {
                                providers::pill(ui, "Pasta ausente", p.danger, 1.0);
                            } else {
                                providers::pill(ui, shown_mode, p.text2, 1.0);
                                ui.label(
                                    RichText::new(&shown_model)
                                        .size(theme::FS_CAPTION)
                                        .color(p.text3),
                                );
                            }
                        });
                        ui.horizontal(|ui| {
                            // Só a pasta: o motor é sempre o Slim, repetir o nome em cada linha não diz nada.
                            // Corta por pasta ("~/…/app"), nunca no meio de um nome.
                            let full = agent::short_path(&proj.path);
                            let font = FontId::monospace(theme::MONO_SMALL);
                            let max_w = ui.available_width() - 4.0;
                            let shown = elide_path(&full, |t| {
                                ui.painter()
                                    .layout_no_wrap(
                                        t.to_owned(),
                                        font.clone(),
                                        Color32::PLACEHOLDER,
                                    )
                                    .size()
                                    .x
                                    <= max_w
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(shown).font(font.clone()).color(if missing {
                                        p.danger
                                    } else {
                                        p.text3
                                    }),
                                )
                                .truncate(),
                            )
                            .on_hover_text(proj.path.display().to_string());
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let dots = icon_button(ui, "⋯", "Ações do projeto", &p);
                        egui::Popup::menu(&dots).show(|ui| {
                            ui.set_width(ACTION_MENU_W);
                            ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                            if menu_item(ui, &p, "✏", "Editar projeto", "").clicked() {
                                self.edit_project(&proj);
                            }
                            if menu_danger(ui, &p, "🗑", "Remover da lista").clicked() {
                                self.dlg.dialog = Some(Dialog::RemoveProject { id: proj.id });
                            }
                        });
                        if !missing && icon_button(ui, "📂", "Abrir no Finder", &p).clicked() {
                            open_in_file_manager(&proj.path);
                        }
                    });
                });
                ui.add_space(theme::SPACE_XS);
            }
        });
    }
}

/// O que vai junto com o app e sob qual licença (os textos completos ficam em `assets/`).
pub(in crate::app) const CREDITS: [(&str, &str); 4] = [
    ("Inter", "Rasmus Andersson. SIL Open Font License 1.1."),
    ("JetBrains Mono", "JetBrains. SIL Open Font License 1.1."),
    ("Ícones Lucide", "Lucide Contributors. Licença ISC."),
    (
        "Logos dos provedores",
        "LobeHub Icons, licença MIT. As marcas pertencem a cada empresa.",
    ),
];

/// A logo no app: só o anel, na cor do texto do tema. O quadrado branco é só do ícone do Dock.
pub(in crate::app) fn paint_logo_mark(ui: &mut Ui, p: &Palette, size: f32) {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Logo do Slim"));
    paint_logo(ui.painter(), r.center(), size * LOGO_MARK, p.ink);
}

pub(in crate::app) fn wordmark_large(ui: &mut Ui, p: &Palette) {
    paint_logo_mark(ui, p, 28.0);
    ui.add_space(theme::SPACE_XS);
    ui.label(
        RichText::new("Slim Desktop")
            .font(theme::medium(theme::FS_PAGE))
            .extra_letter_spacing(theme::TRACK_PAGE)
            .color(p.ink),
    );
}

/// Proporção do anel no ícone (`assets/icon.png`), em fração do lado do quadrado branco: o raio
/// externo e a espessura. No app vale a mesma razão entre a linha e o raio.
pub(in crate::app) const LOGO_RING: f32 = 0.425;
pub(in crate::app) const LOGO_RING_W: f32 = 0.065;
/// Raio externo do anel no app, em fração do espaço reservado à logo (perto do tamanho do texto).
pub(in crate::app) const LOGO_MARK: f32 = 0.34;

/// Marca do app: um anel com o miolo vazio. `r` é o raio externo; a linha não fica mais fina que
/// 1,3 px, para o anel não sumir nos tamanhos pequenos.
pub(in crate::app) fn paint_logo(painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    let w = logo_ring_width(r);
    painter.circle_stroke(c, r - w / 2.0, Stroke::new(w, color));
}

/// Voltas por segundo do arco que gira sobre o anel enquanto o agente trabalha.
pub(in crate::app) const LOGO_SPIN_HZ: f64 = 0.9;

/// Um arco de um quarto de volta sobre o anel do logo, começando em `turn` (0→1, uma volta).
pub(in crate::app) fn paint_logo_arc(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    turn: f32,
    color: Color32,
) {
    let w = logo_ring_width(r);
    let start = turn * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    let pts: Vec<egui::Pos2> = (0..=12)
        .map(|k| {
            let a = start + std::f32::consts::FRAC_PI_2 * (k as f32 / 12.0);
            c + Vec2::new(a.cos(), a.sin()) * (r - w / 2.0)
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(w, color)));
}

pub(in crate::app) fn logo_ring_width(r: f32) -> f32 {
    (r * LOGO_RING_W / LOGO_RING).max(1.3)
}

/// Grupo de opções das Configurações: sem caixa. O diálogo já é a superfície; o nome do grupo
/// e as linhas finas entre as opções separam o bastante, e uma moldura dentro da outra só
/// somava traço.
pub(in crate::app) fn option_group(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// Cabeçalho de cada página das Configurações: título, ação à direita (se houver) e subtítulo.
/// A altura é a mesma com ou sem botão, e toda página tem subtítulo: o conteúdo começa no mesmo
/// lugar em todas as abas. A direita guarda a coluna do × de fechar.
pub(in crate::app) fn page_header(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    sub: &str,
    action: impl FnOnce(&mut Ui),
) {
    page_header_with(
        ui,
        p,
        sub,
        |ui| {
            ui.label(
                RichText::new(title)
                    .font(theme::medium(theme::FS_PAGE))
                    .extra_letter_spacing(theme::TRACK_PAGE),
            );
        },
        action,
    );
}

/// `page_header` com o título desenhado por quem chama (o "Sobre" põe a marca e a versão).
pub(in crate::app) fn page_header_with(
    ui: &mut Ui,
    p: &Palette,
    sub: &str,
    title: impl FnOnce(&mut Ui),
    action: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.set_min_height(theme::BUTTON_HEIGHT);
        title(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(HEADER_CLOSE_W);
            action(ui);
        });
    });
    let sub = prose(ui, sub, p.text2, ui.available_width());
    ui.label(sub);
    ui.add_space(theme::SPACE_XL);
}

/// Nome de um grupo de ajustes, logo acima do cartão: menor e em peso médio, para não se
/// confundir com o título das linhas.
pub(in crate::app) fn settings_group(ui: &mut Ui, p: &Palette, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::medium(theme::FS_SMALL))
            .color(p.text2),
    );
    ui.add_space(theme::SPACE_M);
}

/// Onde fica, na tela, a área que rola das Configurações (gravada a cada quadro).
pub(in crate::app) fn settings_area_id() -> Id {
    Id::unique("configuracoes-area")
}

/// As seções da aba Geral, na ordem da página.
pub(in crate::app) const GENERAL_SECTIONS: [&str; 5] =
    ["Aparência", "Sidebar", "Conversa", "Agente", "Avisos"];

/// Altura da barra de links das seções quando ela fica presa no alto.
pub(in crate::app) const SECTION_BAR_H: f32 = 36.0;

/// A seção à vista: a última cujo começo já passou do alto da área (`top`). No fim da página
/// (o fim dela à vista, depois de rolar), a última que começa dentro da área, que talvez nunca
/// chegue ao alto. `tops` traz o começo de cada seção e, por último, o fim da página.
pub(in crate::app) fn section_in_view(tops: &[f32], top: f32, bottom: f32) -> usize {
    let (starts, end) = tops.split_at(tops.len().saturating_sub(1));
    let passed = starts
        .iter()
        .rposition(|&y| y <= top + SECTION_BAR_H + 12.0)
        .unwrap_or(0);
    let scrolled = starts.first().is_some_and(|&y| y < top);
    if scrolled && end.first().is_some_and(|&e| e <= bottom + 1.0) {
        return starts
            .iter()
            .rposition(|&y| y < bottom)
            .unwrap_or(passed)
            .max(passed);
    }
    passed
}

/// Links de texto para as seções de uma página; a de `current` fica sublinhada, na cor do texto.
pub(in crate::app) fn section_links(
    ui: &mut Ui,
    p: &Palette,
    labels: &[&str],
    current: usize,
) -> Option<usize> {
    let mut pick = None;
    ui.spacing_mut().item_spacing.x = 16.0;
    for (k, label) in labels.iter().enumerate() {
        let galley = ui.painter().layout_no_wrap(
            (*label).to_owned(),
            FontId::proportional(theme::FS_SMALL),
            Color32::PLACEHOLDER,
        );
        let (r, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(0.0, 8.0), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Link, true, k == current, *label)
        });
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        let on = k == current;
        let color = if on {
            p.ink
        } else {
            p.text3.lerp_to_gamma(p.ink, h)
        };
        let text_r = egui::Rect::from_center_size(r.center(), galley.size());
        ui.painter().galley(text_r.min, galley, color);
        if on {
            ui.painter().hline(
                text_r.x_range(),
                text_r.bottom() + 3.0,
                Stroke::new(1.5, p.ink),
            );
        }
        focus_ring(ui, &resp, r.expand(2.0), theme::RADIUS_XS, p);
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            pick = Some(k);
        }
    }
    pick
}

/// Medidas do interruptor.
pub(in crate::app) const SWITCH_W: f32 = 36.0;
pub(in crate::app) const SWITCH_H: f32 = 20.0;

/// Trilha do interruptor (`t`: 0 desligado → 1 ligado; `h`: mouse em cima). Desligado é neutra e
/// escurece com o mouse; ligado é a cor de destaque, que ganha contraste com o mouse.
pub(in crate::app) fn switch_track(p: &Palette, t: f32, h: f32) -> Color32 {
    let off = p.border_strong.lerp_to_gamma(p.text3, 0.35 * h);
    let on = p.accent.lerp_to_gamma(p.ink, 0.12 * h);
    off.lerp_to_gamma(on, t)
}

/// Interruptor liga/desliga: trilha na cor de destaque quando ligado e bolinha que desliza;
/// pressionada, a bolinha estica para o lado para onde vai. Devolve a resposta; quem chama inverte
/// o valor no clique.
pub(in crate::app) fn switch(ui: &mut Ui, p: &Palette, on: bool, label: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(SWITCH_W, SWITCH_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let t = ui.ctx().animate_bool_with_time_and_easing(
        resp.id.with("on"),
        on,
        motion(ui.ctx(), theme::MOTION_MOVE),
        egui::emath::easing::cubic_out,
    );
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    let down = anim(ui, resp.id.with("down"), resp.is_pointer_button_down_on());
    ui.painter().rect_filled(
        r,
        CornerRadius::same((SWITCH_H / 2.0) as u8),
        switch_track(p, t, h),
    );
    let knob_r = SWITCH_H / 2.0 - 2.0;
    let stretch = 4.0 * down;
    let x = egui::lerp(
        (r.left() + SWITCH_H / 2.0)..=(r.right() - SWITCH_H / 2.0),
        t,
    ) + stretch / 2.0 * (1.0 - 2.0 * t);
    let knob = egui::Rect::from_center_size(
        egui::pos2(x, r.center().y),
        Vec2::new(2.0 * knob_r + stretch, 2.0 * knob_r),
    );
    let round = CornerRadius::same(knob_r as u8);
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 1],
            blur: 3,
            spread: 0,
            color: Color32::from_black_alpha(0x30),
        }
        .as_shape(knob, round),
    );
    // No escuro a trilha ligada é clara: a bolinha escurece junto para não sumir nela.
    let knob_fill = if p.dark {
        Color32::WHITE.lerp_to_gamma(p.page, t)
    } else {
        Color32::WHITE
    };
    ui.painter().rect_filled(knob, round, knob_fill);
    focus_ring(ui, &resp, r, (SWITCH_H / 2.0) as u8, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Altura mínima de uma linha de ajuste (sem o respiro de 4 px em cima e embaixo).
pub(in crate::app) const SETTING_ROW_H: f32 = 48.0;

/// Linha só de informação (sem controle): o texto usa a largura toda do cartão.
pub(in crate::app) fn info_row(ui: &mut Ui, p: &Palette, title: &str, desc: &str) {
    ui.add_space(theme::SPACE_XS);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(theme::FS_UI));
        ui.add(egui::Label::new(RichText::new(desc).size(theme::FS_SMALL).color(p.text2)).wrap());
    });
    ui.add_space(theme::SPACE_XS);
}

/// A página Atalhos das Configurações: duas colunas, janela e navegação à esquerda, conversa e
/// sessão à direita.
pub(in crate::app) fn settings_shortcuts(ui: &mut Ui, p: &Palette) {
    const NAV_KEYS: [(&str, &str); 9] = [
        ("⌘ N", "Nova sessão"),
        ("⌘ P", "Paleta rápida de comandos"),
        ("⌘ K", "Buscar sessões na sidebar"),
        ("⌘ B", "Mostrar ou esconder a sidebar"),
        ("⌘ ,", "Abrir as Configurações"),
        ("↑ ↓", "Andar nos menus"),
        ("Esc", "Fechar menu ou janela"),
        ("⌘ +", "Aumentar o texto"),
        ("⌘ −", "Diminuir o texto"),
    ];
    const CHAT_KEYS: [(&str, &str); 10] = [
        ("Enter", "Enviar a mensagem"),
        ("⌥ Enter", "Enviar agora enquanto trabalha"),
        ("⇧ Enter", "Nova linha"),
        ("⇧ Tab", "Trocar o modo do agente"),
        ("⌘ F", "Buscar na conversa"),
        ("⌘ ↓", "Ir para o fim da conversa"),
        ("⌥ ↑ ↓", "Pedido anterior ou seguinte"),
        ("⌘ R", "Renomear a sessão"),
        ("⌘ ⇧ P", "Fixar a sessão"),
        ("⌘ ⇧ A", "Arquivar a sessão"),
    ];
    /// Altura de uma linha de atalho e da tecla dentro dela.
    const KEY_ROW_H: f32 = theme::LIST_STEP;
    const KEY_CAP_H: f32 = 20.0;
    page_header(
        ui,
        p,
        "Atalhos",
        "As teclas para andar pelo app e pela conversa.",
        |_| {},
    );
    let cap_w = NAV_KEYS
        .iter()
        .chain(CHAT_KEYS.iter())
        .map(|(k, _)| {
            tracked(
                ui.painter(),
                &fmt_keys(k),
                FontId::proportional(theme::FS_CAPTION),
                p.text2,
                theme::TRACK_SMALL,
            )
            .size()
            .x + 12.0
        })
        .fold(52.0, f32::max);
    ui.columns(2, |cols| {
        for (col, title, list) in [
            (0, "Janela e navegação", &NAV_KEYS[..]),
            (1, "Conversa e sessão", &CHAT_KEYS[..]),
        ] {
            let ui = &mut cols[col];
            settings_group(ui, p, title);
            for (k, d) in list {
                ui.horizontal(|ui| {
                    let (slot, _) =
                        ui.allocate_exact_size(Vec2::new(cap_w, KEY_ROW_H), Sense::hover());
                    key_cap(
                        ui.painter(),
                        egui::Rect::from_min_size(
                            slot.min + Vec2::new(0.0, (KEY_ROW_H - KEY_CAP_H) / 2.0),
                            Vec2::new(cap_w, KEY_CAP_H),
                        ),
                        k,
                        p,
                    );
                    ui.add_space(theme::SPACE_XS);
                    ui.add(
                        egui::Label::new(RichText::new(*d).size(theme::FS_UI).color(p.text2))
                            .truncate(),
                    );
                });
            }
        }
    });
}

/// Linha de ajuste com interruptor; devolve se o valor mudou.
pub(in crate::app) fn switch_row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    desc: &str,
    on: &mut bool,
) -> bool {
    let mut changed = false;
    setting_row(ui, p, title, desc, SWITCH_W + 12.0, |ui| {
        if switch(ui, p, *on, title).clicked() {
            *on = !*on;
            changed = true;
        }
    });
    changed
}

/// Linha de ajuste: título e descrição à esquerda, controle à direita. `reserve` é a largura
/// guardada para o controle; a descrição quebra antes de encostar nele.
pub(in crate::app) fn setting_row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    desc: &str,
    reserve: f32,
    control: impl FnOnce(&mut Ui),
) {
    // Sem fio entre as linhas: 2 px aqui, a linha de 48 e os 6 px entre itens dão o passo de 56.
    ui.add_space(theme::SPACE_XXS);
    ui.horizontal(|ui| {
        // Todas as linhas com a mesma altura, com ou sem descrição.
        ui.set_min_height(SETTING_ROW_H);
        if desc.is_empty() {
            // Só o título: fica centrado na altura do controle à direita.
            ui.label(RichText::new(title).size(theme::FS_UI));
        } else {
            // A coluna de texto começa no alto da linha; o respiro medido a centra na altura
            // mínima, como o controle à direita.
            let text_w = ui.available_width() - reserve;
            let desc = prose(ui, desc, p.text2, text_w);
            let h = ui
                .painter()
                .layout_no_wrap(title.to_owned(), FontId::proportional(theme::FS_UI), p.ink)
                .size()
                .y
                + 2.0
                + desc.size().y;
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(((SETTING_ROW_H - h) / 2.0).max(0.0));
                ui.label(RichText::new(title).size(theme::FS_UI));
                ui.label(desc);
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

/// Linha de escolha dos menus: texto (e descrição) à esquerda, ✓ à direita na escolhida e fundo
/// ao passar o mouse. `lead` é um ícone antes do texto.
pub(in crate::app) fn pick_row(
    ui: &mut Ui,
    p: &Palette,
    lead: Option<(&str, Color32)>,
    title: &str,
    desc: &str,
    selected: bool,
) -> egui::Response {
    MenuRow {
        lead,
        title,
        desc,
        selected,
        ..MenuRow::default()
    }
    .show(ui, p)
}

/// Linha de menu: ícone, título, descrição opcional, um dado à direita (ex.: "200k") e o ✓ da
/// escolhida. Alturas fixas (32 ou 48 px) e o mesmo recuo em todos os menus. `hot` é o destaque
/// do teclado; quando vem, ele manda no fundo em vez do mouse.
#[derive(Default)]
pub(in crate::app) struct MenuRow<'a> {
    pub(in crate::app) lead: Option<(&'a str, Color32)>,
    pub(in crate::app) title: &'a str,
    pub(in crate::app) desc: &'a str,
    pub(in crate::app) trailing: &'a str,
    pub(in crate::app) selected: bool,
    pub(in crate::app) hot: Option<bool>,
    /// Recuo extra à esquerda (modelos sob o provedor).
    pub(in crate::app) indent: f32,
    /// Ação que apaga algo: texto em vermelho.
    pub(in crate::app) danger: bool,
    /// O dado à direita é um identificador (ex.: o apelido do modelo): vai em mono.
    pub(in crate::app) mono_trailing: bool,
}

/// Recuo do conteúdo das linhas de menu; o ícone da busca usa a mesma vertical.
pub(in crate::app) const MENU_PAD: f32 = 10.0;

/// Quantas letras de descrição cabem numa linha dos menus do campo, com ícone e ✓: além disso
/// ela termina em reticências.
#[cfg(test)]
pub(in crate::app) const MENU_DESC_MAX: usize = 44;
/// O swarm no menu de modo: nesta sessão ou numa nova.
pub(in crate::app) const SWARM_HERE: &str = "Esta sessão coordena uma equipe de agentes.";
pub(in crate::app) const SWARM_NEW: &str = "Abre uma sessão para coordenar uma equipe.";

/// Largura de todos os menus de ações (⋯, clique direito, conta, filtros): a mesma em toda parte.
pub(in crate::app) const ACTION_MENU_W: f32 = 260.0;

impl MenuRow<'_> {
    pub(in crate::app) fn show(self, ui: &mut Ui, p: &Palette) -> egui::Response {
        let h = if self.desc.is_empty() {
            theme::ROW_H
        } else {
            theme::ROW_H_DESC
        };
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, self.selected, self.title)
        });
        ax_clip(ui, &resp);
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let lit = anim(
            ui,
            resp.id.with("hover"),
            self.hot.unwrap_or(resp.hovered()),
        );
        // A linha sob o mouse (ou o teclado) sobe um degrau; a escolhida recebe fundo sutil em repouso.
        let hover_bg = if p.dark {
            theme::raised_fill(p)
        } else {
            p.highlight
        };
        let rest_alpha: f32 = if self.selected {
            if p.dark { 0.45 } else { 0.55 }
        } else {
            0.0
        };
        let fill = if resp.is_pointer_button_down_on() {
            p.border
        } else {
            hover_bg.gamma_multiply(rest_alpha.max(lit))
        };
        // Com recuo, o fundo começa no recuo: a linha fica visivelmente dentro do grupo.
        let shape = egui::Rect::from_min_max(egui::pos2(r.left() + self.indent, r.top()), r.max);
        ui.painter()
            .rect_filled(shape, CornerRadius::same(theme::ROW_RADIUS), fill);
        let title_y = if self.desc.is_empty() {
            r.center().y
        } else {
            r.top() + 16.0
        };
        let mut x = r.left() + MENU_PAD + self.indent;
        if let Some((glyph, color)) = self.lead {
            paint_icon(
                ui.painter(),
                egui::pos2(x + ICON / 2.0, title_y),
                glyph,
                ICON,
                color,
            );
            x += ICON + 9.0;
        }
        let mut right = r.right() - MENU_PAD;
        if self.selected {
            paint_icon(
                ui.painter(),
                egui::pos2(right - 7.0, title_y),
                "✓",
                14.0,
                p.ink,
            );
            right -= 14.0 + 10.0;
        }
        if !self.trailing.is_empty() {
            let font = if self.mono_trailing {
                FontId::monospace(theme::MONO_SMALL)
            } else {
                FontId::proportional(theme::FS_CAPTION)
            };
            let t = ui
                .painter()
                .layout_no_wrap(self.trailing.to_owned(), font, p.text3);
            ui.painter().galley(
                egui::pos2(right - t.size().x, title_y - t.size().y / 2.0),
                t.clone(),
                p.text3,
            );
            right -= t.size().x + 10.0;
        }
        let max_w = right - x;
        // Hierarquia por tom e peso: a escolhida ganha peso médio e tinta plena; as outras ficam um passo abaixo.
        let ink = if self.danger {
            p.danger
        } else if self.selected {
            p.ink
        } else {
            p.ink.lerp_to_gamma(p.text2, 0.4 * (1.0 - lit))
        };
        let title_font = if self.selected {
            theme::medium(theme::FS_UI)
        } else {
            FontId::proportional(theme::FS_UI)
        };
        paint_elided(
            ui.painter(),
            egui::pos2(x, title_y),
            self.title,
            title_font,
            ink,
            max_w,
        );
        if !self.desc.is_empty() {
            paint_elided(
                ui.painter(),
                egui::pos2(x, r.top() + 33.0),
                self.desc,
                FontId::proportional(theme::FS_SMALL),
                p.text2,
                max_w,
            );
        }
        focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
        resp
    }
}
