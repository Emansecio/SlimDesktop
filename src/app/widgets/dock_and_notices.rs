use crate::app::*;
/// Respiro interno dos avisos.
pub(in crate::app) const NOTICE_MARGIN: Margin = Margin {
    left: 14,
    right: 14,
    top: 12,
    bottom: 12,
};

/// Respiro de uma faixa da bandeja acima do campo e a altura do miolo dela: com os dois, toda
/// faixa de uma linha mede 32 (o miolo é a altura do botão pequeno).
pub(in crate::app) const DOCK_PAD: Margin = Margin {
    left: 6,
    right: 6,
    top: 2,
    bottom: 2,
};
pub(in crate::app) const DOCK_ROW_H: f32 = theme::BUTTON_HEIGHT_SM;
/// A partir da borda interna da faixa: o centro do ícone e o começo do texto.
pub(in crate::app) const DOCK_ICON_X: f32 = 13.0;
pub(in crate::app) const DOCK_TEXT_X: f32 = 28.0;

/// Uma faixa da bandeja acima do campo (`App::dock`): o mesmo respiro em todas. O fundo, a borda
/// e o fio entre as faixas são da bandeja.
pub(in crate::app) fn dock_row<R>(
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    dock_frame(ui, DOCK_PAD, add)
}

/// O que um chip abre, logo embaixo da linha dele e sem respiro entre os dois.
pub(in crate::app) fn dock_body<R>(
    ui: &mut Ui,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    dock_frame(ui, Margin { top: 0, ..DOCK_PAD }, add)
}

pub(in crate::app) fn dock_frame<R>(
    ui: &mut Ui,
    margin: Margin,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    })
}

/// As peças de trabalho da bandeja, que dividem a linha de chips (`App::work_strip`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum TrayPart {
    Plan,
    Queue,
    Subagents,
    Jobs,
}

/// O resumo de uma peça na linha de chips.
pub(in crate::app) struct TrayChip {
    pub(in crate::app) part: TrayPart,
    /// O nome da peça, para o leitor de tela.
    pub(in crate::app) name: &'static str,
    pub(in crate::app) icon: &'static str,
    /// O que um clique abre (a dica com o chip fechado).
    pub(in crate::app) hint: &'static str,
    pub(in crate::app) text: String,
    /// O texto é o assunto do momento (a tarefa atual), não um rótulo.
    pub(in crate::app) strong: bool,
    /// À direita, em algarismos alinhados ("2 de 5", o tempo).
    pub(in crate::app) meta: String,
    /// Trabalhando: um giro no lugar do ícone.
    pub(in crate::app) busy: bool,
    pub(in crate::app) failed: bool,
    /// A peça já terminou e pode sair da bandeja: a dica do ✕.
    pub(in crate::app) clear: Option<&'static str>,
}

impl TrayChip {
    pub(in crate::app) fn new(
        part: TrayPart,
        name: &'static str,
        icon: &'static str,
        hint: &'static str,
    ) -> Self {
        TrayChip {
            part,
            name,
            icon,
            hint,
            text: String::new(),
            strong: false,
            meta: String::new(),
            busy: false,
            failed: false,
            clear: None,
        }
    }
}

pub(in crate::app) enum ChipPick {
    Toggle,
    Clear,
}

/// Vão entre os chips da linha.
pub(in crate::app) const CHIP_GAP: f32 = theme::SPACE_XS;
/// Largura do ✕ de um chip e da seta dele.
pub(in crate::app) const CHIP_END_W: f32 = 24.0;

/// Calcula a largura de uma pílula semântica compacta (`FS_CAPTION`, padding horizontal 6 px).
pub(in crate::app) fn measure_status_pill(
    painter: &egui::Painter,
    label: &str,
    font: FontId,
    fg: Color32,
) -> (std::sync::Arc<egui::Galley>, Vec2) {
    let g = painter.layout_no_wrap(label.to_owned(), font, fg);
    let size = Vec2::new(g.size().x + 12.0, 17.0);
    (g, size)
}

/// Pinta uma pílula semântica com fundo tingido e borda suave centrada verticalmente em `left_center`.
pub(in crate::app) fn paint_status_pill(
    painter: &egui::Painter,
    p: &Palette,
    left_center: egui::Pos2,
    pill: (std::sync::Arc<egui::Galley>, Vec2),
    fg: Color32,
    tint: Option<Color32>,
    alpha: f32,
) -> egui::Rect {
    let (galley, size) = pill;
    let rect = egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - size.y * 0.5),
        size,
    );
    let fill = match tint {
        Some(c) => p.surface.lerp_to_gamma(c, if p.dark { 0.16 } else { 0.10 }),
        None => p.highlight,
    }
    .gamma_multiply(alpha);
    let stroke_c = match tint {
        Some(c) => p.border.lerp_to_gamma(c, 0.36),
        None => p.border,
    }
    .gamma_multiply(alpha);
    painter.rect(
        rect,
        CornerRadius::same(theme::RADIUS_FULL),
        fill,
        Stroke::new(1.0, stroke_c),
        egui::StrokeKind::Inside,
    );
    let g_size = galley.size();
    painter.galley(
        egui::pos2(
            rect.left() + (rect.width() - g_size.x) * 0.5,
            rect.center().y - g_size.y * 0.5,
        ),
        galley,
        fg.gamma_multiply(alpha),
    );
    rect
}

/// Pílula semântica inline dentro de um layout horizontal (`ui`).
pub(in crate::app) fn status_pill_ui(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    tone: Color32,
) -> egui::Response {
    let pill = measure_status_pill(
        ui.painter(),
        label,
        FontId::monospace(theme::MONO_SMALL),
        tone,
    );
    let (rect, resp) = ui.allocate_exact_size(pill.1, Sense::hover());
    paint_status_pill(
        ui.painter(),
        p,
        rect.left_center(),
        pill,
        tone,
        Some(tone),
        1.0,
    );
    resp
}

/// Um chip da bandeja em `r`: ícone (ou giro), texto cortado no que couber, o número e a seta que
/// abre a peça; com `clear`, o ✕ que a dispensa.
pub(in crate::app) fn tray_chip(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    r: egui::Rect,
    chip: &TrayChip,
    open: bool,
) -> Option<ChipPick> {
    let hit = if chip.clear.is_some() {
        r.with_max_x(r.right() - CHIP_END_W)
    } else {
        r
    };
    let resp = ui.interact(hit, id, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            open,
            format!("{}: {} {}", chip.name, chip.text, chip.meta),
        )
    });
    let h = anim(ui, id.with("hover"), resp.hovered());
    let o = anim(ui, id.with("open"), open);
    // Aberto, o chip fica marcado: é ele que diz de quem é a lista embaixo.
    rect_fill(
        ui.painter(),
        hit,
        theme::ROW_RADIUS,
        p.hover.gamma_multiply(h.max(o)),
    );
    let mid = r.center().y;
    let icon_at = egui::pos2(r.left() + DOCK_ICON_X, mid);
    if chip.busy {
        spinner(ui, icon_at, 3.5, p.accent);
    } else {
        paint_icon(
            ui.painter(),
            icon_at,
            chip.icon,
            13.0,
            if chip.failed { p.danger } else { p.text3 },
        );
    }
    let painter = ui.painter();
    paint_chevron(
        painter,
        egui::pos2(hit.right() - CHIP_END_W / 2.0, mid),
        o,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    let font = FontId::proportional(theme::FS_SMALL);
    let mut right = hit.right() - CHIP_END_W;
    if !chip.meta.is_empty() {
        right -= tabular_width(painter, &chip.meta, &font);
        paint_tabular(painter, egui::pos2(right, mid), &chip.meta, &font, p.text3);
        right -= theme::SPACE_M;
    }
    let (main_text, fail_badge) = if chip.failed {
        match chip.text.split_once(" · ") {
            Some((head, tail)) => (head, Some(tail)),
            None => (chip.text.as_str(), None),
        }
    } else {
        (chip.text.as_str(), None)
    };
    let left = r.left() + DOCK_TEXT_X;
    let badge = fail_badge.map(|tail| {
        measure_status_pill(
            painter,
            tail,
            FontId::proportional(theme::FS_CAPTION),
            p.danger,
        )
    });
    let badge_reserve = badge.as_ref().map_or(0.0, |(_, sz)| sz.x + theme::SPACE_S);
    let (font, color) = if chip.strong {
        (theme::medium(theme::FS_SMALL), p.ink)
    } else {
        (font, p.text2.lerp_to_gamma(p.ink, h))
    };
    let t_rect = paint_elided(
        painter,
        egui::pos2(left, mid),
        main_text,
        font,
        color,
        (right - badge_reserve - left).max(0.0),
    );
    if let Some((bg_g, bg_sz)) = badge {
        let bx = t_rect.right() + theme::SPACE_S;
        if bx + bg_sz.x <= right + 2.0 {
            paint_status_pill(
                painter,
                p,
                egui::pos2(bx, mid),
                (bg_g, bg_sz),
                p.danger,
                Some(p.danger),
                1.0,
            );
        }
    }
    focus_ring(ui, &resp, hit, theme::ROW_RADIUS, p);
    let mut pick = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if open { "Recolher" } else { chip.hint })
        .clicked()
        .then_some(ChipPick::Toggle);
    if let Some(tip) = chip.clear {
        let end = egui::Rect::from_min_max(egui::pos2(hit.right(), r.top()), r.max);
        child_in(ui, end, Layout::right_to_left(Align::Center), |bar| {
            if bar_icon(bar, "✕", tip, p).clicked() {
                pick = Some(ChipPick::Clear);
            }
        });
    }
    pick
}

/// A lista do plano: cresce só até a altura real dos itens (teto de `PLAN_LIST_MAX_H`), sem
/// colapsar no `ScrollArea` e sem reservar espaço morto quando há poucos itens.
pub(in crate::app) fn plan_body(
    ui: &mut Ui,
    p: &Palette,
    sid: u64,
    items: &[(String, TodoState)],
    rich_bg: bool,
) {
    let draw = |ui: &mut Ui| {
        egui::Frame::new()
            .inner_margin(Margin {
                left: 6,
                right: 6,
                top: 0,
                bottom: 4,
            })
            .show(ui, |ui| todo_rows(ui, p, items));
    };
    if items.len() as f32 * 24.0 + 10.0 <= PLAN_LIST_MAX_H {
        draw(ui);
    } else {
        let out = egui::ScrollArea::vertical()
            .id_salt(("plano-lista", sid))
            .min_scrolled_height(PLAN_LIST_MAX_H)
            .max_height(PLAN_LIST_MAX_H)
            .auto_shrink([false, false])
            .show(ui, draw);
        if !rich_bg {
            scroll_fades(ui, &out, p.surface);
        }
    }
}

/// Os comandos em segundo plano de uma conversa, como o Slim os deu neste quadro.
pub(in crate::app) struct JobsPart {
    pub(in crate::app) id: String,
    pub(in crate::app) cwd: PathBuf,
    pub(in crate::app) running: Vec<crate::slim::JobView>,
    pub(in crate::app) done_all: Vec<crate::slim::JobView>,
}

impl JobsPart {
    /// Os terminados que ainda aparecem: sem os dispensados, até `JOBS_DONE_SHOWN`.
    pub(in crate::app) fn done(
        &self,
        dismissed: Option<&HashSet<String>>,
    ) -> Vec<&crate::slim::JobView> {
        self.done_all
            .iter()
            .filter(|j| !dismissed.is_some_and(|set| set.contains(&j.id)))
            .take(JOBS_DONE_SHOWN)
            .collect()
    }
}

/// O texto do chip dos comandos: quantos rodam ou, sem nenhum rodando, quantos terminaram.
pub(in crate::app) fn jobs_summary(running: usize, done: usize, failed: usize) -> String {
    match (running, failed) {
        (0, 0) => plural(done, "comando terminado", "comandos terminados"),
        (0, _) => format!(
            "{} · {}",
            plural(done, "comando terminado", "comandos terminados"),
            plural(failed, "falhou", "falharam")
        ),
        _ => plural(running, "comando rodando", "comandos rodando"),
    }
}

/// Um comando terminou mal: é o que pinta o estado dele (e o do chip) de vermelho.
pub(in crate::app) fn job_failed(j: &crate::slim::JobView) -> bool {
    j.outcome
        .as_deref()
        .is_some_and(|o| o.starts_with("falhou") || o.contains("erro"))
}

/// Uma linha por comando: o estado, o comando em mono e, à direita, o tempo; com o mouse em cima,
/// as ações no lugar do tempo (links curtos, sem botões ocupando a linha toda).
pub(in crate::app) fn job_row(
    ui: &mut Ui,
    p: &Palette,
    j: &crate::slim::JobView,
    act: &mut Option<(String, Option<bool>)>,
    dismiss_one: &mut Option<String>,
) {
    let (r, row) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), JOB_ROW_H), Sense::hover());
    let hovered = ui.rect_contains_pointer(r);
    let h = anim(ui, row.id.with(("job-hover", &j.id)), hovered);
    if h > 0.0 {
        rect_fill(
            ui.painter(),
            r,
            theme::ROW_RADIUS,
            p.hover.gamma_multiply(h),
        );
    }
    let failed = job_failed(j);
    let dur = fmt_secs(j.elapsed_s);
    let outcome_label = match &j.outcome {
        Some(outcome) => Some(outcome.as_str()),
        None if j.state != "running" => Some("parando"),
        None => None,
    };
    let dur_font = FontId::proportional(theme::FS_CAPTION);
    let dur_w = tabular_width(ui.painter(), &dur, &dur_font);
    let pill = outcome_label.map(|lbl| {
        let fg = if failed { p.danger } else { p.text3 };
        let tint = failed.then_some(p.danger);
        (
            measure_status_pill(ui.painter(), lbl, dur_font.clone(), fg),
            fg,
            tint,
        )
    });
    let meta_alpha = 1.0 - h;
    if meta_alpha > 0.01 {
        let dur_x = r.right() - 8.0 - dur_w;
        paint_tabular(
            ui.painter(),
            egui::pos2(dur_x, r.center().y),
            &dur,
            &dur_font,
            (if failed { p.danger } else { p.text3 }).gamma_multiply(meta_alpha),
        );
        if let Some(((pg, psz), fg, tint)) = &pill {
            paint_status_pill(
                ui.painter(),
                p,
                egui::pos2(dur_x - theme::SPACE_M - psz.x, r.center().y),
                (std::sync::Arc::clone(pg), *psz),
                *fg,
                *tint,
                meta_alpha,
            );
        }
    }
    let right_edge = if h > 0.01 {
        child_in(
            ui,
            r.shrink2(Vec2::new(8.0, 0.0)),
            Layout::right_to_left(Align::Center),
            |bar| {
                bar.multiply_opacity(h);
                bar.spacing_mut().item_spacing.x = 12.0;
                if j.outcome.is_some() {
                    if text_link(bar, "Dispensar", theme::FS_CAPTION, p)
                        .on_hover_text("Tira este comando da lista")
                        .clicked()
                    {
                        *dismiss_one = Some(j.id.clone());
                    }
                } else {
                    if text_link(bar, "Parar", theme::FS_CAPTION, p)
                        .on_hover_text("Encerra o comando (só no Acesso total)")
                        .clicked()
                    {
                        *act = Some((j.id.clone(), Some(false)));
                    }
                    if text_link(bar, "Ctrl-C", theme::FS_CAPTION, p)
                        .on_hover_text("Interrompe o comando como um Ctrl-C (só no Acesso total)")
                        .clicked()
                    {
                        *act = Some((j.id.clone(), Some(true)));
                    }
                }
                if text_link(bar, "Ver saída", theme::FS_CAPTION, p)
                    .on_hover_text("Mostra o fim da saída na conversa")
                    .clicked()
                {
                    *act = Some((j.id.clone(), None));
                }
                bar.min_rect().left() - 12.0
            },
        )
    } else {
        let pill_w = pill
            .as_ref()
            .map_or(0.0, |((_, psz), _, _)| psz.x + theme::SPACE_M);
        r.right() - 8.0 - dur_w - pill_w - 12.0
    };
    let mark = egui::pos2(r.left() + DOCK_ICON_X, r.center().y);
    if j.outcome.is_none() {
        spinner(ui, mark, 3.5, p.accent);
    } else {
        ui.painter()
            .circle_filled(mark, 2.5, if failed { p.danger } else { p.text3 });
    }
    let cmd_left = r.left() + DOCK_TEXT_X;
    let first = j.command.lines().next().unwrap_or("").trim();
    let cmd_c = if j.outcome.is_some() { p.text2 } else { p.ink };
    paint_elided(
        ui.painter(),
        egui::pos2(cmd_left, r.center().y),
        first,
        FontId::monospace(theme::MONO),
        cmd_c,
        (right_edge - cmd_left).max(0.0),
    );
    let who = if j.user {
        "Começado por você (!&)"
    } else {
        "Começado pelo agente"
    };
    row.on_hover_text(format!("{}\n{who}", j.command));
}

/// Aviso na largura da conversa (erro, recuperação, agente parado), com filete/fundo sutil
/// opcional na cor semântica (`p.danger` para erro fatal, `p.warning` para espera).
pub(in crate::app) fn notice_card_tinted<R>(
    ui: &mut Ui,
    p: &Palette,
    accent: Option<Color32>,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    notice_card_styled(ui, p, accent, false, add)
}

/// Variante de `notice_card_tinted` adaptada ao papel de parede/shader (`rich_bg`).
pub(in crate::app) fn notice_card_styled<R>(
    ui: &mut Ui,
    p: &Palette,
    accent: Option<Color32>,
    rich_bg: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let style = theme::adaptive_surface(p, theme::SurfaceRole::Card, rich_bg, accent);
    let fill = if rich_bg {
        style.fill
    } else {
        accent.map_or(p.surface, |c| {
            p.surface.lerp_to_gamma(c, if p.dark { 0.04 } else { 0.03 })
        })
    };
    // Sem faixa lateral: o ícone, a borda e o fundo tingidos já dizem o tom.
    card(
        ui,
        fill,
        style.stroke,
        theme::CARD_RADIUS,
        NOTICE_MARGIN,
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(NOTICE_GAP, 4.0);
            add(ui)
        },
    )
}

fn looks_technical_error_detail(text: &str) -> bool {
    if text.contains('_') || text.contains("::") || text.contains('{') || text.contains('}') {
        return true;
    }
    let low = text.to_ascii_lowercase();
    [
        "http ",
        "status ",
        "error:",
        "exception",
        "timeout",
        "timed out",
        "overloaded",
        "rate limit",
        "unauthorized",
        "forbidden",
        "bad gateway",
        "safety filter",
        "retries exhausted",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

/// Detalhe técnico de erro fatal: detalhes técnicos ou longos vão em caixa monoespaçada compacta;
/// acima de 3 linhas ou 280 chars oferece toggle de 1 clique ("Ver detalhe completo").
pub(in crate::app) fn notice_error_detail(ui: &mut Ui, p: &Palette, id: Id, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let long = lines.len() > 3 || text.chars().count() > 280;
    if !long && !looks_technical_error_detail(text) {
        notice_detail(ui, p, text);
        return;
    }
    let open = !long || temp_flag(ui, id);
    let preview: String = if open {
        text.to_string()
    } else {
        let head = lines.iter().take(3).copied().collect::<Vec<_>>().join("\n");
        elide_chars(&head, 260)
    };
    let show_preview = |ui: &mut Ui| {
        wrap_label(
            ui,
            &preview,
            FontId::monospace(theme::MONO_SMALL),
            p.text2,
            true,
        );
    };
    code_card(ui, p, Margin::symmetric(10, 7), |ui| {
        if open && lines.len() > 10 {
            let out = egui::ScrollArea::vertical()
                .id_salt(id.with("scroll"))
                .min_scrolled_height(180.0)
                .max_height(220.0)
                .auto_shrink([false, true])
                .show(ui, show_preview);
            scroll_fades(ui, &out, p.code_bg);
        } else {
            show_preview(ui);
        }
    });
    if !long {
        return;
    }
    let label = if open {
        "Ocultar detalhe completo".to_string()
    } else {
        format!(
            "Ver detalhe completo ({})",
            plural(lines.len(), "linha", "linhas")
        )
    };
    if hand(text_link(ui, &label, theme::FS_CAPTION, p)).clicked() {
        set_temp(ui.ctx(), id, !open);
    }
}

/// Cabeçalho de um aviso: o ícone, o título (quebra se precisar) e, na ponta direita, um dado
/// curto (ex.: há quanto tempo).
pub(in crate::app) fn notice_head(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    tint: Color32,
    title: &str,
    right: Option<&str>,
) {
    let title_font = theme::medium(theme::FS_UI);
    // As três peças seguem a primeira linha do título (ele pode quebrar): o ícone centrado nela
    // e o dado da direita na mesma linha de base. Antes cada um se alinhava por conta própria
    // (título no topo, os outros no meio da caixa do ícone) e a linha saía torta.
    let title_h = ui
        .painter()
        .layout_no_wrap("Ag".to_owned(), title_font.clone(), p.ink)
        .size()
        .y;
    let line = title_h.max(NOTICE_ICON);
    let pad = (line - title_h) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = NOTICE_GAP;
        let (r, _) = ui.allocate_exact_size(Vec2::new(NOTICE_ICON, line), Sense::hover());
        if tint == p.danger || tint == p.warning {
            ui.painter().circle_filled(
                r.center(),
                10.0,
                tint.gamma_multiply(if p.dark { 0.14 } else { 0.10 }),
            );
        }
        paint_icon(ui.painter(), r.center(), icon, 14.5, tint);
        let right_g = right.map(|a| {
            ui.painter().layout_no_wrap(
                a.to_owned(),
                FontId::proportional(theme::FS_CAPTION),
                p.text3,
            )
        });
        let right_w = right_g.as_ref().map_or(0.0, |g| g.size().x + 12.0);
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - right_w);
            ui.add_space(pad);
            ui.add(
                egui::Label::new(RichText::new(title).font(title_font).color(p.ink))
                    .wrap()
                    .selectable(true),
            );
        });
        if let Some(g) = right_g {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x, line), Sense::hover());
                let y = r.top() + pad + (title_h - g.size().y) * FONT_ASCENT;
                ui.painter().galley(egui::pos2(r.left(), y), g, p.text3);
            });
        }
    });
}

/// Quanto da altura de uma linha fica acima da linha de base, na fonte da interface: dois textos
/// de tamanhos diferentes dividem a linha de base quando o menor desce essa fração da diferença.
pub(in crate::app) const FONT_ASCENT: f32 = 0.8;

/// Corpo de um aviso, recuado até a vertical do título.
pub(in crate::app) fn notice_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        // `add_space` não soma o vão entre peças: o corpo começa onde o título começa.
        ui.add_space(NOTICE_ICON + NOTICE_GAP);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner
    })
    .inner
}

/// Texto de apoio de um aviso (o motivo, o que cada botão faz).
pub(in crate::app) fn notice_detail(ui: &mut Ui, p: &Palette, text: &str) {
    let g = prose(ui, text, p.text2, ui.available_width());
    ui.add(egui::Label::new(g).selectable(true));
}

/// Texto secundário que quebra em linhas (descrição de uma opção, detalhe de um aviso): no
/// tamanho pequeno e com a entrelinha de leitura. A do egui (~1,2) cola uma linha na outra.
pub(in crate::app) fn prose(
    ui: &Ui,
    text: &str,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat {
        font_id: FontId::proportional(theme::FS_SMALL),
        color,
        line_height: Some(theme::FS_SMALL * theme::PROSE_LINE),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// Opção de uma pergunta do agente: uma linha na largura do cartão, com o título e, embaixo, a
/// descrição inteira (quebra em vez de cortar ou de ficar escondida numa dica).
pub(in crate::app) fn option_row(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    desc: &str,
) -> egui::Response {
    const PAD: Vec2 = Vec2::new(12.0, 8.0);
    let w = ui.available_width();
    let inner = (w - PAD.x * 2.0).max(40.0);
    let t = ui.painter().layout(
        title.to_owned(),
        FontId::proportional(theme::FS_UI),
        p.ink,
        inner,
    );
    let d = (!desc.is_empty()).then(|| prose(ui, desc, p.text2, inner));
    let content = t.size().y + d.as_ref().map_or(0.0, |d| 2.0 + d.size().y);
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(w, (content + PAD.y * 2.0).max(theme::ROW_H)),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            if desc.is_empty() {
                title.to_owned()
            } else {
                format!("{title}. {desc}")
            },
        )
    });
    if ui.is_rect_visible(r) {
        let lit = hover_anim(ui, &resp);
        let fill = if resp.is_pointer_button_down_on() {
            p.border
        } else {
            (if p.dark {
                theme::raised_fill(p)
            } else {
                p.highlight
            })
            .gamma_multiply(lit)
        };
        rect_box(
            ui.painter(),
            r,
            theme::ROW_RADIUS,
            fill,
            Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, lit)),
        );
        let top = r.top() + (r.height() - content) / 2.0;
        let x = r.left() + PAD.x;
        let th = t.size().y;
        ui.painter().galley(egui::pos2(x, top), t, p.ink);
        if let Some(d) = d {
            ui.painter()
                .galley(egui::pos2(x, top + th + 2.0), d, p.text3);
        }
    }
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

/// Altura máxima (px) da lista aberta no plano fixo acima do campo.
pub(in crate::app) const PLAN_LIST_MAX_H: f32 = 180.0;

/// Lista de tarefas do agente num passo da conversa.
pub(in crate::app) fn todo_list(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    code_card(ui, p, Margin::symmetric(10, 8), |ui| {
        todo_rows(ui, p, items)
    });
}

/// Itens da lista: feita (✓, apagada), em andamento (em destaque) e por fazer (○).
pub(in crate::app) fn todo_rows(ui: &mut Ui, p: &Palette, items: &[(String, TodoState)]) {
    ui.set_width(ui.available_width());
    if items.len() >= 2 {
        let done = items.iter().filter(|(_, s)| *s == TodoState::Done).count() as f32;
        let frac = (done / items.len() as f32).clamp(0.0, 1.0);
        let bar_id = ui.scope_id().with("todo-progress");
        let shown = ease_to(ui.ctx(), bar_id, frac, theme::MOTION_MOVE);
        let (track, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
        let bar_r = track.shrink2(Vec2::new(2.0, 0.5));
        rect_fill(ui.painter(), bar_r, theme::RADIUS_XXS, p.border);
        if shown > 0.005 {
            let fill_r = egui::Rect::from_min_size(
                bar_r.min,
                Vec2::new(bar_r.width() * shown, bar_r.height()),
            );
            let tone = if frac >= 1.0 { p.success } else { p.accent };
            rect_fill(ui.painter(), fill_r, theme::RADIUS_XXS, tone);
        }
        ui.add_space(theme::SPACE_XS);
    }
    ui.spacing_mut().item_spacing.y = 4.0;
    for (text, state) in items {
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            // As três marcas no mesmo tamanho: ✓ feita, anel com miolo na atual, anel vazio na que falta.
            let rich = match state {
                TodoState::Done => RichText::new(text).size(theme::FS_SMALL).color(p.text3),
                TodoState::Doing => RichText::new(text)
                    .font(theme::medium(theme::FS_SMALL))
                    .color(p.ink),
                TodoState::Todo => RichText::new(text).size(theme::FS_SMALL).color(p.text2),
            };
            match state {
                TodoState::Done => paint_icon(ui.painter(), icon.center(), "✓", 13.0, p.text3),
                TodoState::Doing => {
                    ui.painter()
                        .circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.ink));
                    ui.painter().circle_filled(icon.center(), 2.2, p.ink);
                }
                TodoState::Todo => {
                    ui.painter()
                        .circle_stroke(icon.center(), 4.5, Stroke::new(1.2, p.text3));
                }
            }
            ui.add(egui::Label::new(rich).wrap());
        });
    }
}

/// Aviso estruturado de um comando em segundo plano que terminou ("shell-183 · falhou · exit 1 · 4s").
pub(in crate::app) struct JobNotice<'a> {
    pub(in crate::app) id: &'a str,
    /// Como terminou, com o código se não foi zero ("falhou · exit 1").
    pub(in crate::app) outcome: String,
    /// Verbo curto de estado ("falhou", "cancelado", "perdido", ...).
    pub(in crate::app) status: String,
    /// Código de saída se presente ("exit 2").
    pub(in crate::app) exit_code: Option<String>,
    #[cfg(test)]
    pub(in crate::app) secs: Option<u64>,
    /// Duração formatada para alinhar na coluna da direita ("776 ms", "38 s", "1m 12s").
    pub(in crate::app) duration: Option<String>,
    pub(in crate::app) failed: bool,
    pub(in crate::app) canceled: bool,
}

pub(in crate::app) fn job_notice(text: &str) -> Option<JobNotice<'_>> {
    let text = text.trim();
    if text.contains('\n') {
        return None;
    }
    let mut parts: Vec<&str> = text.split(" · ").map(str::trim).collect();
    let id = parts.first().copied().filter(|id| {
        id.strip_prefix("shell-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })?;
    let (secs, duration) = parts
        .last()
        .filter(|_| parts.len() >= 3)
        .and_then(|t| crate::fmt::parse_duration_token(t))
        .map_or((None, None), |(s, d)| {
            parts.pop();
            (s, Some(d))
        });
    #[cfg(not(test))]
    let _ = secs;
    let rest = parts.get(1..).filter(|rest| !rest.is_empty())?;
    let outcome = rest.join(" · ");
    let mut status_parts = Vec::new();
    let mut exit_code = None;
    for &p in rest {
        if exit_code.is_none() && crate::fmt::parse_exit_code(p).is_some() {
            exit_code = Some(p.to_owned());
        } else {
            status_parts.push(p);
        }
    }
    let status = if status_parts.is_empty() {
        outcome.clone()
    } else {
        status_parts.join(" · ")
    };
    let failed = ["falhou", "perdido", "interrompido"]
        .iter()
        .any(|s| outcome.starts_with(s));
    let canceled = outcome.starts_with("cancelad");
    Some(JobNotice {
        id,
        outcome,
        status,
        exit_code,
        #[cfg(test)]
        secs,
        duration,
        failed,
        canceled,
    })
}

/// Linha estruturada de comando em segundo plano (usada dentro de `work_group` e de cartões avulsos):
/// ícone semântico, verbo, id monoespaçado, pílulas de estado/código e duração alinhada à direita.
pub(in crate::app) fn paint_bg_job_row(
    ui: &mut Ui,
    p: &Palette,
    job: &JobNotice<'_>,
    standalone: bool,
    row_h: f32,
    enter: f32,
) -> egui::Response {
    let row_h = if row_h > 0.0 { row_h } else { theme::ROW_DENSE };
    let (slot, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("Segundo plano {} {}", job.id, job.outcome),
        )
    });
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(slot) {
        return resp;
    }
    let mut r = slot;
    let dy = if motion(ui.ctx(), 1.0) > 0.0 {
        (1.0 - enter) * 4.0
    } else {
        0.0
    };
    r = r.translate(Vec2::new(0.0, dy));
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(slot.union(r)));
    ui.multiply_opacity(enter);
    let h = hover_anim(ui, &resp);
    let press = if resp.is_pointer_button_down_on() {
        1.0
    } else {
        0.0
    };
    if h > 0.0 || press > 0.0 {
        let fill = p
            .hover
            .lerp_to_gamma(p.border, press)
            .gamma_multiply(h.max(press));
        rect_fill(ui.painter(), r, theme::RADIUS_S, fill);
    }
    let painter = ui.painter();
    let cy = r.center().y;
    let (icon_x, text_x) = if standalone {
        // Card avulso usa `Margin::symmetric(8, 4)`, alinhando à grade `14 / 28 px` da coluna.
        (
            theme::TIMELINE_CHEVRON_X - 8.0,
            theme::TIMELINE_TEXT_X - 8.0,
        )
    } else {
        (STEP_ICON_X, STEP_TEXT_X)
    };
    let icon_pos = egui::pos2(r.left() + icon_x, cy);
    if job.failed {
        paint_icon(
            painter,
            icon_pos,
            "fail",
            theme::TIMELINE_ICON_SIZE,
            p.danger,
        );
    } else {
        paint_icon(
            painter,
            icon_pos,
            ">_",
            theme::TIMELINE_ICON_SIZE,
            p.text3.lerp_to_gamma(p.ink, h),
        );
    }
    let verb_c = p.text3.lerp_to_gamma(p.text2, h);
    let id_c = p.text2.lerp_to_gamma(p.ink, h);
    let mut at = r.left() + text_x;
    let dur_font = FontId::proportional(theme::FS_CAPTION);
    let dur_w = job
        .duration
        .as_deref()
        .map_or(0.0, |d| tabular_width(painter, d, &dur_font) + 12.0);
    let chev_w = if h > 0.05 { 14.0 * h } else { 0.0 };
    let max_right = r.right() - 10.0 - dur_w - chev_w;
    let vr = paint_elided(
        painter,
        egui::pos2(at, cy),
        "Segundo plano",
        FontId::proportional(theme::FS_SMALL),
        verb_c,
        (max_right - at).max(0.0),
    );
    at = vr.right() + 6.0;
    if at + 24.0 < max_right {
        let ir = paint_elided(
            painter,
            egui::pos2(at, cy),
            job.id,
            FontId::monospace(theme::MONO_SMALL),
            id_c,
            (max_right - at).max(0.0),
        );
        at = ir.right() + 8.0;
    }
    let st_fg = if job.failed { p.danger } else { p.text2 };
    let st_tint = job.failed.then_some(p.danger);
    let (st_g, st_sz) = measure_status_pill(painter, &job.status, dur_font.clone(), st_fg);
    if at + st_sz.x <= max_right {
        let pr = paint_status_pill(
            painter,
            p,
            egui::pos2(at, cy),
            (st_g, st_sz),
            st_fg,
            st_tint,
            1.0,
        );
        at = pr.right() + 6.0;
    }
    if let Some(code) = &job.exit_code {
        let code_lbl = crate::fmt::format_exit_code(code);
        let code_fg = if job.failed { p.danger } else { p.text3 };
        let (cg, csz) = measure_status_pill(
            painter,
            &code_lbl,
            FontId::monospace(theme::MONO_SMALL),
            code_fg,
        );
        if at + csz.x <= max_right {
            paint_status_pill(
                painter,
                p,
                egui::pos2(at, cy),
                (cg, csz),
                code_fg,
                job.failed.then_some(p.danger),
                1.0,
            );
        }
    }
    if let Some(d) = &job.duration {
        let dw = tabular_width(painter, d, &dur_font);
        let dx = r.right() - 10.0 - dw - chev_w;
        let dc = if job.failed { p.danger } else { p.text3 };
        paint_tabular(painter, egui::pos2(dx, cy), d, &dur_font, dc);
    }
    if h > 0.05 {
        paint_icon(
            painter,
            egui::pos2(r.right() - 8.0, cy),
            "›",
            12.0,
            p.text3.lerp_to_gamma(p.ink, h).gamma_multiply(h),
        );
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    hand(resp)
        .on_hover_text("Comando que o agente deixou em segundo plano. Clique para ver a saída.")
}

pub(in crate::app) fn empty_note(ui: &mut Ui, p: &Palette, glyph: &str, text: &str) {
    empty_state(ui, p, glyph, text, None);
}

/// Aviso de painel vazio: ícone e frase (em linhas curtas, centradas) no centro do espaço que
/// sobra; com `action`, um botão logo abaixo. Diz se o botão foi clicado.
pub(in crate::app) fn empty_state(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    text: &str,
    action: Option<&str>,
) -> bool {
    let r = ui.available_rect_before_wrap();
    let c = egui::pos2(r.center().x, r.top() + (r.height() * 0.4).min(220.0));
    paint_icon(
        ui.painter(),
        c - Vec2::new(0.0, 16.0),
        glyph,
        22.0,
        p.text3.gamma_multiply(0.7),
    );
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(theme::FS_UI),
        p.text2,
        (r.width() - 48.0).clamp(120.0, 320.0),
    );
    job.halign = Align::Center;
    let g = ui.painter().layout_job(job);
    let bottom = c.y + 3.0 + g.size().y;
    ui.painter().galley(egui::pos2(c.x, c.y + 3.0), g, p.text3);
    let Some(label) = action else { return false };
    let b = Btn::new(label, Kind::Secondary).small();
    let at = egui::Rect::from_min_size(
        egui::pos2(c.x - b.width(ui) / 2.0, bottom + 14.0),
        Vec2::new(b.width(ui), theme::BUTTON_HEIGHT_SM),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
        b.show(ui, p).clicked()
    })
    .inner
}

/// Uma notificação para os avisos de um quadro: um só vira "título da sessão / o que houve";
/// vários viram uma contagem.
pub(in crate::app) fn notice_text(notices: &[(String, String)]) -> Option<(String, String)> {
    match notices {
        [] => None,
        [(title, body)] => Some((title.clone(), body.clone())),
        many => {
            let names: Vec<&str> = many.iter().map(|(t, _)| t.as_str()).collect();
            Some((
                format!("{} sessões pedem atenção", many.len()),
                elide_chars(&names.join(", "), 120),
            ))
        }
    }
}

/// Notificação do sistema. No macOS vai pelo `osascript` (o texto entra como argumento, sem
/// virar código AppleScript); clicar nela não abre o app, que não é um pacote .app.
pub(in crate::app) fn notify_system(title: &str, body: &str) {
    // Nos testes nada aparece na tela de quem está usando o computador.
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if let Ok(mut child) = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                title,
                body,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let _ = std::thread::Builder::new()
                .name("slim-reap".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
    #[cfg(any(not(target_os = "macos"), test))]
    let _ = (title, body);
}
