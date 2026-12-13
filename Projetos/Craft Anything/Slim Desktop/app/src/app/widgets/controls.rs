use crate::app::*;
/// As três opções do seletor de tema, com os ícones.
pub(in crate::app) fn theme_items(
    p: &Palette,
) -> [(&'static str, Option<(&'static str, Color32)>); 3] {
    [
        ("Sistema", Some(("◐", p.ink))),
        ("Claro", Some(("☀", p.ink))),
        ("Escuro", Some(("☾", p.ink))),
    ]
}

/// Altura dos títulos de seção da sidebar.
pub(in crate::app) const SECTION_H: f32 = theme::ROW_DENSE;
/// Respiro acima do convite de uma tela vazia.
pub(in crate::app) const EMPTY_STATE_TOP: f32 = theme::SPACE_XXL + theme::SPACE_XL;

/// Título de seção da sidebar ("Fixadas", "Projetos"), no eixo dos nomes de projeto e de sessão.
pub(in crate::app) fn section_label(
    ui: &mut Ui,
    t: &str,
    p: &Palette,
) -> (egui::Rect, egui::Response) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), SECTION_H), Sense::hover());
    let g = tracked(
        ui.painter(),
        t,
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
        theme::TRACK_SMALL,
    );
    ui.painter().galley(
        rect.left_center() + Vec2::new(SESSION_X, -g.size().y / 2.0),
        g,
        Color32::PLACEHOLDER,
    );
    (rect, resp)
}

/// Título de seção que abre e fecha ("Arquivadas"): a linha inteira é o alvo, com a seta ao lado
/// do nome (como nos projetos) e a contagem na coluna dos indicadores.
pub(in crate::app) fn section_toggle(
    ui: &mut Ui,
    t: &str,
    count: usize,
    open: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), SECTION_H), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, open, format!("{t}: {count}"))
    });
    let h = hover_anim(ui, &resp);
    if h > 0.0 {
        rect_fill(
            ui.painter(),
            rect,
            theme::ROW_RADIUS,
            p.hover.gamma_multiply(h),
        );
    }
    let color = p.text3.lerp_to_gamma(p.text2, h);
    let g = tracked(
        ui.painter(),
        t,
        FontId::proportional(theme::FS_CAPTION),
        color,
        theme::TRACK_SMALL,
    );
    let name = egui::Rect::from_min_size(
        rect.left_center() + Vec2::new(SESSION_X, -g.size().y / 2.0),
        g.size(),
    );
    ui.painter().galley(name.min, g, Color32::PLACEHOLDER);
    let open_t = ease_to(
        ui.ctx(),
        resp.id.with("open"),
        if open { 1.0 } else { 0.0 },
        theme::MOTION_MOVE,
    );
    paint_chevron(
        ui.painter(),
        name.right_center() + Vec2::new(9.0, 0.5),
        open_t,
        color,
    );
    paint_text(
        ui.painter(),
        egui::pos2(rect.right() - 12.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        &count.to_string(),
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
    );
    focus_ring(ui, &resp, rect, theme::ROW_RADIUS, p);
    resp
}

/// Colunas de ação na ponta direita das linhas da sidebar, da borda para dentro:
/// índice 0 = menu (`dx = 15`), índice 1 = ação ao lado (`dx = 42`), índice 2 = próxima (`dx = 69`).
pub(in crate::app) fn edge_actions_n<const N: usize>(right_center: egui::Pos2) -> [egui::Rect; N] {
    std::array::from_fn(|i| {
        let dx = 15.0 + i as f32 * 27.0;
        egui::Rect::from_center_size(right_center - Vec2::new(dx, 0.0), Vec2::splat(26.0))
    })
}

/// As duas colunas de ação na ponta direita das linhas da sidebar: a da borda (o menu) e a do
/// lado (a ação direta). As mesmas no rótulo "Projetos" e nos projetos.
pub(in crate::app) fn edge_actions(right_center: egui::Pos2) -> [egui::Rect; 2] {
    edge_actions_n::<2>(right_center)
}

/// As ordens da lista de projetos, com o ícone e o nome de cada uma no menu.
pub(in crate::app) const SORT_CHOICES: [(SortOrder, &str, &str); 3] = [
    (SortOrder::Recent, "⏱", "Mais recentes"),
    (SortOrder::Alphabetical, "A–Z", "Alfabética"),
    (SortOrder::Manual, "☰", "Manual"),
];

/// Texto numa linha com espaço extra entre as letras (ver `theme::TRACK_SMALL`).
pub(in crate::app) fn tracked(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    spacing: f32,
) -> std::sync::Arc<egui::Galley> {
    let format = egui::text::TextFormat {
        font_id: font,
        color,
        extra_letter_spacing: spacing,
        ..Default::default()
    };
    painter.layout_job(egui::text::LayoutJob::single_section(
        text.to_owned(),
        format,
    ))
}

/// Altura das etiquetas em pílula.
pub(in crate::app) const TAG_H: f32 = 18.0;

pub(in crate::app) fn tag_width(painter: &egui::Painter, text: &str) -> f32 {
    (tracked(
        painter,
        text,
        FontId::proportional(theme::FS_CAPTION),
        Color32::PLACEHOLDER,
        theme::TRACK_SMALL,
    )
    .size()
    .x + 14.0)
        .max(TAG_H)
}

/// Etiqueta em pílula ("Padrão", "em uso", contagens), a partir do meio da borda esquerda.
pub(in crate::app) fn paint_tag(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    ink: Color32,
    fill: Color32,
) -> egui::Rect {
    let g = tracked(
        painter,
        text,
        FontId::proportional(theme::FS_CAPTION),
        ink,
        theme::TRACK_SMALL,
    );
    let r = egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - TAG_H / 2.0),
        Vec2::new((g.size().x + 14.0).max(TAG_H), TAG_H),
    );
    rect_fill(painter, r, (TAG_H / 2.0) as u8, fill);
    painter.galley(r.center() - g.size() / 2.0, g, ink);
    r
}

/// Rótulo de campo: 18 px acima (separa os grupos) e os 6 px do egui até o campo.
pub(in crate::app) fn field_label(ui: &mut Ui, t: &str, p: &Palette) {
    ui.add_space(theme::SPACE_L);
    ui.label(
        RichText::new(t)
            .font(theme::medium(theme::FS_SMALL))
            .color(p.text2),
    );
}

/// Recuo dos campos de formulário: com uma linha de texto dá a altura dos botões (36).
pub(in crate::app) const FIELD_PAD: Margin = Margin {
    left: 12,
    right: 12,
    top: 9,
    bottom: 9,
};

/// Campo de texto de formulário: 38 px, largura toda.
pub(in crate::app) fn text_field(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(
        TextEdit::singleline(text)
            .desired_width(f32::INFINITY)
            .margin(FIELD_PAD)
            .hint_text(hint),
    )
}

/// Campo da pasta: o botão de escolher fica dentro do próprio campo, à direita.
/// A janela do Finder abre sem travar o app; `pending` recebe a pasta quando a pessoa escolhe.
pub(in crate::app) fn folder_field(
    ui: &mut Ui,
    path: &mut String,
    pending: &mut bg::BgSlot<Option<PathBuf>>,
    p: &Palette,
) -> egui::Response {
    field_label(ui, "Pasta", p);
    if let Some(Some(dir)) = pending.poll() {
        // O nome não é preenchido: o campo mostra o nome da pasta como sugestão.
        *path = dir.display().to_string();
    }
    let busy = pending.is_busy();
    let pick_w = Btn::new("Escolher", Kind::Secondary)
        .small()
        .radius(theme::RADIUS_S)
        .width(ui);
    let mut pick = Btn::new(if busy { "Abrindo" } else { "Escolher" }, Kind::Secondary)
        .small()
        .radius(theme::RADIUS_S);
    pick.min.x = pick_w;
    let pad = Margin {
        right: (pick_w + 12.0) as i8,
        ..FIELD_PAD
    };
    let field_resp = ui.add(
        TextEdit::singleline(path)
            .desired_width(f32::INFINITY)
            .margin(pad)
            .font(egui::TextStyle::Monospace)
            .hint_text(
                RichText::new("Escolha a pasta ou cole o caminho dela")
                    .font(FontId::monospace(theme::MONO))
                    .color(p.text3),
            ),
    );
    let r = field_resp.rect;
    let slot = egui::Rect::from_min_max(
        egui::pos2(r.right() - pick_w - 4.0, r.top()),
        egui::pos2(r.right() - 4.0, r.bottom()),
    );
    let clicked = child_in(ui, slot, Layout::right_to_left(Align::Center), |inner| {
        pick.show(inner, p)
            .on_hover_text("Escolher a pasta no Finder")
            .clicked()
    });
    if clicked && !busy {
        let start = PathBuf::from(path.trim());
        let mut dlg = rfd::AsyncFileDialog::new();
        if start.is_dir() {
            dlg = dlg.set_directory(&start);
        }
        // Criado aqui (na thread da interface) o painel já começa a abrir; a espera fica noutra thread.
        let choice = dlg.pick_folder();
        pending.spawn(ui.ctx(), move || {
            crate::util::block_on(choice).map(|h| h.path().to_path_buf())
        });
    }
    field_resp
}

/// Placa do projeto: neutra, só a pasta em cinza. O projeto se reconhece pelo nome ao lado.
pub(in crate::app) fn project_tile(painter: &egui::Painter, r: egui::Rect, p: &Palette) {
    rect_box(
        painter,
        r,
        (r.width() * 0.26) as u8,
        p.hover,
        Stroke::new(1.0, p.border),
    );
    paint_glyph(painter, r.shrink(r.width() * 0.24), "📁", p.text2);
}

/// Contorno de um retângulo arredondado como linha fechada (para o tracejado).
pub(in crate::app) fn rounded_rect_points(r: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let corners = [
        (egui::pos2(r.right() - rad, r.top() + rad), -90.0_f32),
        (egui::pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (egui::pos2(r.left() + rad, r.bottom() - rad), 90.0),
        (egui::pos2(r.left() + rad, r.top() + rad), 180.0),
    ];
    let mut pts = Vec::with_capacity(4 * 7 + 1);
    for (c, start) in corners {
        for k in 0..=6 {
            let a = (start + 15.0 * k as f32).to_radians();
            pts.push(c + rad * Vec2::new(a.cos(), a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

/// Até duas iniciais de um nome: "slim-desktop" → "SD", "Thiago Santos" → "TS", "app" → "A".
pub(in crate::app) fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || "-_./".contains(c))
        .filter(|w| w.chars().next().is_some_and(char::is_alphanumeric))
        .collect();
    let first = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [a, .., b] if words.len() > 2 && name.contains(' ') => format!("{}{}", first(a), first(b)),
        [a, b, ..] => format!("{}{}", first(a), first(b)),
    }
}

/// Caminho que cabe na largura, cortado por pasta: mantém o começo ("~") e as últimas pastas
/// que couberem ("~/…/projetos/app"). Se nem a última pasta couber, corta o meio dela.
pub(in crate::app) fn elide_path(full: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(full) {
        return full.to_string();
    }
    let parts: Vec<&str> = full.trim_end_matches('/').split('/').collect();
    if parts.len() < 3 {
        return elide_middle(full, full.chars().count() * 2 / 3);
    }
    let head = parts[0];
    let mut best = None;
    for k in (2..parts.len()).rev() {
        let t = format!("{head}/…/{}", parts[k..].join("/"));
        if fits(&t) {
            best = Some(t);
        } else {
            break;
        }
    }
    best.unwrap_or_else(|| {
        let last = format!("…/{}", parts[parts.len() - 1]);
        if fits(&last) {
            last
        } else {
            elide_middle(&last, 24)
        }
    })
}

/// Opção de "Tamanho do texto" mais perto do zoom atual.
pub(in crate::app) fn nearest_step(scale: f32) -> usize {
    ZOOM_STEPS
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
        .map_or(1, |(i, _)| i)
}

/// Ícone de cada modo: olho (só lê), lista (planeja), lápis (edita), `</>` (código: acesso total
/// por programas) e cadeado aberto em tom de atenção (acesso total sem confirmação).
pub(in crate::app) fn mode_icon(a: Autonomy, p: &Palette) -> (&'static str, Color32) {
    match a {
        Autonomy::ReadOnly => ("eye", p.text2),
        Autonomy::Plan => ("☑", p.text2),
        Autonomy::Edit => ("✏", p.text2),
        Autonomy::Full => ("lock-open", p.warning),
        Autonomy::Code => ("code", p.text2),
    }
}

/// Placa de um objeto (projeto ou sessão): a marca dele, o nome e uma linha de detalhe.
/// `well` põe a placa num quadro, para mostrar o que um diálogo de exclusão vai remover.
pub(in crate::app) fn plate(
    ui: &mut Ui,
    p: &Palette,
    tile: f32,
    well: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect),
    title: &str,
    sub: &str,
) {
    let frame = if well {
        egui::Frame::new()
            .fill(if p.dark { p.highlight } else { p.surface })
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
            .inner_margin(Margin::same(theme::SPACE_L as i8))
    } else {
        egui::Frame::NONE
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_L;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(tile), Sense::hover());
            paint(ui.painter(), r);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                // No alto de um diálogo, o título de todos os diálogos; dentro de um poço, o do texto.
                let title_sz = if well {
                    theme::FS_READ
                } else {
                    theme::FS_TITLE
                };
                ui.add(
                    egui::Label::new(RichText::new(title).font(theme::medium(title_sz))).truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(sub).size(theme::FS_SMALL).color(p.text3))
                        .truncate(),
                );
            });
        });
    });
}

/// Botão pequeno compacto reutilizado nos painéis e listas.
#[inline]
pub(in crate::app) fn btn_sm(ui: &mut Ui, label: &str, kind: Kind, p: &Palette) -> egui::Response {
    Btn::new(label, kind).small().show(ui, p)
}

/// O que um diálogo de exclusão faz: a perda em tinta e, em cinza, o que continua como está.
pub(in crate::app) fn consequence(ui: &mut Ui, p: &Palette, lose: &str, keep: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme::SPACE_S;
        let w = ui.available_width();
        let lose_fmt = egui::TextFormat {
            font_id: FontId::proportional(theme::FS_UI),
            color: p.ink,
            line_height: Some(theme::FS_UI * theme::PROSE_LINE),
            ..Default::default()
        };
        let mut lose_job = egui::text::LayoutJob::single_section(lose.to_owned(), lose_fmt);
        lose_job.wrap.max_width = w;
        ui.add(egui::Label::new(ui.painter().layout_job(lose_job)));
        let keep_g = prose(ui, keep, p.text2, w);
        ui.add(egui::Label::new(keep_g));
    });
}

/// Rodapé de um formulário: aviso de erro completo acima (sem truncar) e os botões à direita.
pub(in crate::app) fn footer(ui: &mut Ui, p: &Palette, error: &str, buttons: impl FnOnce(&mut Ui)) {
    if !error.is_empty() {
        let fill = p
            .surface
            .lerp_to_gamma(p.danger, if p.dark { 0.12 } else { 0.08 });
        let stroke = Stroke::new(1.0, p.border.lerp_to_gamma(p.danger, 0.35));
        egui::Frame::new()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(theme::RADIUS_S))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                    paint_icon(ui.painter(), dot.center(), "alert", 13.5, p.danger);
                    ui.add(
                        egui::Label::new(
                            RichText::new(error).color(p.danger).size(theme::FS_SMALL),
                        )
                        .wrap(),
                    );
                });
            });
        ui.add_space(theme::SPACE_M);
    }
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            buttons(ui);
        },
    );
}

/// Respiro de cada lado do texto num segmento, e o vão entre a trilha e a pastilha.
pub(in crate::app) const SEG_PAD: f32 = 14.0;
pub(in crate::app) const SEG_INSET: f32 = 3.0;

/// Largura do texto (e do ícone) de cada opção, medida no peso da escolhida: a trilha não
/// muda de tamanho quando a escolha muda.
pub(in crate::app) fn seg_contents(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> Vec<f32> {
    items
        .iter()
        .map(|(label, dot)| {
            let (name, num) = label.split_once('\t').unwrap_or((label, ""));
            let name_w = if name.is_empty() {
                0.0
            } else {
                plain_width(ui.painter(), name, theme::medium(theme::FS_UI))
            };
            let badge_w = if num.is_empty() {
                0.0
            } else {
                let gap = if name.is_empty() { 0.0 } else { 6.0 };
                let nw = plain_width(ui.painter(), num, FontId::monospace(theme::MONO_SMALL));
                gap + nw + 10.0
            };
            name_w + badge_w + if dot.is_some() { ICON + ICON_GAP } else { 0.0 }
        })
        .collect()
}

/// Largura justa para um controle segmentado: o texto de cada opção com o mesmo respiro.
pub(in crate::app) fn seg_fit_width(ui: &Ui, items: &[(&str, Option<(&str, Color32)>)]) -> f32 {
    (seg_contents(ui, items)
        .iter()
        .map(|c| c + 2.0 * SEG_PAD)
        .sum::<f32>()
        + 2.0 * SEG_INSET)
        .ceil()
}

/// Transição direcional suave para o painel lateral direito: desliza 10 px com `cubic_out`
/// (`MOTION_MOVE`) e cruza opacidade a partir de 0.35 (sem flash em branco).
pub(in crate::app) fn ws_tab_enter<R>(
    ui: &mut Ui,
    id: Id,
    tab: usize,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let key = id.with("ws-entrada");
    let now = ui.input(|i| i.time);
    let (last, mut since, mut sign) = ui
        .data(|d| d.get_temp::<(usize, f64, f32)>(key))
        .unwrap_or((tab, f64::NEG_INFINITY, 0.0));
    if last != tab {
        (since, sign) = (now, if tab > last { 1.0 } else { -1.0 });
    }
    set_temp(ui.ctx(), key, (tab, since, sign));
    let dur = motion(ui.ctx(), theme::MOTION_MOVE);
    let t = if dur > 0.0 {
        anim_progress(ui.ctx(), since, dur as f64)
    } else {
        1.0
    };
    let rect = ui
        .available_rect_before_wrap()
        .translate(Vec2::new((1.0 - t) * 10.0 * sign, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(key)
            .max_rect(rect)
            .layout(*ui.layout()),
        |ui| {
            let alpha = 0.35 + 0.65 * t;
            ui.multiply_opacity(alpha);
            add(ui)
        },
    )
    .inner
}

/// Cartão de seção do painel direito: elevação sutil com borda hairline e destaque interno no escuro.
pub(in crate::app) fn ws_section_card<R>(
    ui: &mut Ui,
    p: &Palette,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let fill = if p.dark { p.surface } else { p.raised };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_M))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    if p.dark {
        let r = resp.response.rect;
        let inset = f32::from(theme::RADIUS_M);
        if r.width() > inset * 2.0 {
            ui.painter().line_segment(
                [
                    egui::pos2(r.left() + inset, r.top() + 1.0),
                    egui::pos2(r.right() - inset, r.top() + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(0x0d)),
            );
        }
    }
    resp.inner
}

/// Selo semântico compacto (status git, tipo de memória, hit rate de cache, estado preparado).
pub(in crate::app) fn ws_status_pill(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    mono: bool,
) -> egui::Response {
    let font = if mono {
        FontId::monospace(theme::MONO_SMALL)
    } else {
        theme::medium(theme::FS_CAPTION)
    };
    let galley = measure_text(ui.painter(), label, font);
    let pad = Vec2::new(6.0, 2.0);
    let size = Vec2::new(
        galley.size().x + 2.0 * pad.x,
        (galley.size().y + 2.0 * pad.y).max(18.0),
    );
    let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
    rect_box(
        ui.painter(),
        r,
        theme::RADIUS_XS,
        tone.gamma_multiply(0.14),
        Stroke::new(1.0, tone.gamma_multiply(0.32)),
    );
    galley_mid_y(ui.painter(), r.left() + pad.x, r.center().y, galley, tone);
    resp
}

/// Conteúdo de uma aba das `segmented`: ao trocar de aba, o novo esmaece por `MOTION_FAST` e
/// chega 4 px do lado da aba de onde veio.
pub(in crate::app) fn tab_enter<R>(
    ui: &mut Ui,
    id: Id,
    tab: usize,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let key = id.with("entrada");
    let now = ui.input(|i| i.time);
    let (last, mut since, mut sign) = ui
        .data(|d| d.get_temp::<(usize, f64, f32)>(key))
        .unwrap_or((tab, f64::NEG_INFINITY, 0.0));
    if last != tab {
        (since, sign) = (now, if tab > last { 1.0 } else { -1.0 });
    }
    set_temp(ui.ctx(), key, (tab, since, sign));
    let dur = motion(ui.ctx(), theme::MOTION_FAST);
    let t = if dur > 0.0 {
        anim_progress(ui.ctx(), since, dur as f64)
    } else {
        1.0
    };
    let rect = ui
        .available_rect_before_wrap()
        .translate(Vec2::new((1.0 - t) * 4.0 * sign, 0.0));
    // Id fixo: as áreas de rolagem e animações dentro não dependem do que veio antes na tela.
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(key)
            .max_rect(rect)
            .layout(*ui.layout()),
        |ui| {
            ui.multiply_opacity(t);
            add(ui)
        },
    )
    .inner
}

/// Fundo de uma opção não escolhida com o mouse em cima (`h`) ou pressionada: uma pastilha
/// fantasma que mostra onde o clique vai cair.
pub(in crate::app) fn seg_ghost(p: &Palette, h: f32, down: bool) -> Color32 {
    if down {
        p.border_strong.gamma_multiply(0.7)
    } else {
        p.border.gamma_multiply(h)
    }
}

/// Cor do ícone de uma opção: aceso na escolhida; nas outras, apagado até o mouse chegar.
pub(in crate::app) fn seg_icon_color(p: &Palette, on: bool, h: f32) -> Color32 {
    if on {
        p.ink
    } else {
        p.text3.lerp_to_gamma(p.text2, h)
    }
}

/// Controle segmentado: uma trilha com as opções lado a lado e uma pastilha que desliza até a
/// escolhida. Cada segmento tem o tamanho do texto, com a sobra da trilha dividida por igual.
/// `items` são o texto e, se houver, um ícone. Devolve o índice clicado.
pub(in crate::app) fn segmented(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    width: f32,
    items: &[(&str, Option<(&str, Color32)>)],
    selected: usize,
) -> Option<usize> {
    segmented_sized(
        ui,
        p,
        id,
        Vec2::new(width, theme::BUTTON_HEIGHT),
        items,
        &[],
        selected,
    )
}

pub(in crate::app) struct SegTrack {
    pub(in crate::app) id: Id,
    pub(in crate::app) rect: egui::Rect,
    pub(in crate::app) track_radius: u8,
    pub(in crate::app) pill_radius: u8,
    pub(in crate::app) inset: f32,
    pub(in crate::app) selected: usize,
    pub(in crate::app) hover_cursor: bool,
}

pub(in crate::app) fn segmented_core<'a>(
    ui: &mut Ui,
    p: &Palette,
    track: SegTrack,
    spans: &[(f32, f32)],
    label_for: impl Fn(usize) -> String,
    tooltip_for: impl Fn(usize) -> Option<&'a str>,
    paint_item: impl Fn(&mut Ui, usize, egui::Rect, bool, f32),
) -> Option<usize> {
    let rect = |(left, w): (f32, f32)| {
        egui::Rect::from_min_size(
            track.rect.min + Vec2::new(left, track.inset),
            Vec2::new(w, track.rect.height() - 2.0 * track.inset),
        )
    };
    ui.painter()
        .add(theme::well(track.rect, track.track_radius, p));
    let ghosts = ui.painter().add(egui::Shape::Noop);
    let sel = track.selected.min(spans.len().saturating_sub(1));
    if let Some(&(left, w)) = spans.get(sel) {
        let left = ease_to(ui.ctx(), track.id.with("l"), left, theme::MOTION_MOVE);
        let w = ease_to(ui.ctx(), track.id.with("w"), w, theme::MOTION_MOVE);
        ui.painter()
            .extend(theme::raised(rect((left, w)), track.pill_radius, p));
    }
    let mut clicked = None;
    let mut under = Vec::new();
    for (i, &span) in spans.iter().enumerate() {
        let r = rect(span);
        let resp = ui.interact(r, track.id.with(i), Sense::click());
        let on = i == sel;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label_for(i))
        });
        let resp = match tooltip_for(i) {
            Some(tip) => resp.on_hover_text(tip),
            None => resp,
        };
        if resp.clicked() && !on {
            clicked = Some(i);
        }
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        if !on {
            let fill = seg_ghost(p, h, resp.is_pointer_button_down_on());
            if fill.a() > 0 {
                under.push(egui::Shape::rect_filled(
                    pressed(ui, &resp, r),
                    CornerRadius::same(track.pill_radius),
                    fill,
                ));
            }
            if track.hover_cursor && resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        paint_item(ui, i, r, on, h);
        focus_ring(ui, &resp, r, track.pill_radius, p);
    }
    ui.painter().set(ghosts, egui::Shape::Vec(under));
    clicked
}

fn seg_spans(track_w: f32, inset: f32, contents: &[f32]) -> Vec<(f32, f32)> {
    let extra = ((track_w - 2.0 * inset - contents.iter().sum::<f32>())
        / contents.len().max(1) as f32)
        .max(0.0);
    let mut x = inset;
    contents
        .iter()
        .map(|c| {
            let s = (x, c + extra);
            x += c + extra;
            s
        })
        .collect()
}

/// O `segmented` numa altura própria. `names`, quando vem, dá a cada opção o nome que o leitor
/// de tela diz e que aparece na dica: é o que uma opção só de ícone precisa.
pub(in crate::app) fn segmented_sized(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    size: Vec2,
    items: &[(&str, Option<(&str, Color32)>)],
    names: &[&str],
    selected: usize,
) -> Option<usize> {
    let (track, _) = ui.allocate_exact_size(size, Sense::hover());
    let spans = seg_spans(track.width(), SEG_INSET, &seg_contents(ui, items));
    segmented_core(
        ui,
        p,
        SegTrack {
            id,
            rect: track,
            track_radius: theme::BUTTON_RADIUS,
            pill_radius: theme::BUTTON_RADIUS - 3,
            inset: SEG_INSET,
            selected,
            hover_cursor: true,
        },
        &spans,
        |i| {
            names
                .get(i)
                .copied()
                .map_or_else(|| items[i].0.replace('\t', " "), str::to_owned)
        },
        |i| names.get(i).copied(),
        |ui, i, r, on, h| {
            let (label, dot) = items[i];
            let (name, num) = label.split_once('\t').unwrap_or((label, ""));
            let font = if on {
                theme::medium(theme::FS_UI)
            } else {
                FontId::proportional(theme::FS_UI)
            };
            let ink = if on {
                p.ink
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            };
            let name_galley = (!name.is_empty()).then(|| measure_text(ui.painter(), name, font));
            let num_galley = (!num.is_empty())
                .then(|| measure_text(ui.painter(), num, FontId::monospace(theme::MONO_SMALL)));
            let name_w = name_galley.as_ref().map_or(0.0, |g| g.size().x);
            let badge_w = num_galley.as_ref().map_or(0.0, |g| g.size().x + 10.0);
            let badge_gap = if name_galley.is_some() && num_galley.is_some() {
                6.0
            } else {
                0.0
            };
            let content =
                name_w + badge_gap + badge_w + if dot.is_some() { ICON + ICON_GAP } else { 0.0 };
            let mut at = r.center().x - content / 2.0;
            if let Some((glyph, dot_color)) = dot {
                let color = if dot_color == p.ink || dot_color == p.text2 {
                    seg_icon_color(p, on, h)
                } else if on {
                    dot_color
                } else {
                    dot_color.gamma_multiply(0.75 + 0.25 * h)
                };
                paint_icon(
                    ui.painter(),
                    egui::pos2(at + ICON / 2.0, r.center().y),
                    glyph,
                    ICON,
                    color,
                );
                at += ICON + ICON_GAP;
            }
            if let Some(galley) = name_galley {
                galley_mid_y(ui.painter(), at, r.center().y, galley, ink);
                at += name_w + badge_gap;
            }
            if let Some(ng) = num_galley {
                let badge_h = 16.0;
                let badge_r = egui::Rect::from_min_size(
                    egui::pos2(at, r.center().y - badge_h / 2.0),
                    Vec2::new(badge_w, badge_h),
                );
                let pill_fill = if on {
                    p.border_strong
                        .gamma_multiply(if p.dark { 0.55 } else { 0.35 })
                } else {
                    p.border.gamma_multiply(0.75 + 0.25 * h)
                };
                let pill_ink = if on {
                    p.ink
                } else {
                    p.text3.lerp_to_gamma(p.text2, h)
                };
                rect_fill(ui.painter(), badge_r, theme::RADIUS_XS, pill_fill);
                galley_mid_y(
                    ui.painter(),
                    badge_r.center().x - ng.size().x / 2.0,
                    badge_r.center().y,
                    ng,
                    pill_ink,
                );
            }
        },
    )
}

/// Par de cores `(esquerda, direita)` para o gradiente sutil do esforço de raciocínio conforme
/// `t` em `0.0..=1.0` (Padrão → Baixo → Médio → Alto → Máximo).
pub(in crate::app) fn effort_gradient_pair(t: f32, dark: bool) -> (Color32, Color32) {
    const DARK: [(f32, [f32; 3], [f32; 3]); 5] = [
        (0.00, [118.0, 128.0, 150.0], [148.0, 158.0, 178.0]), // Padrão: ardósia neutra
        (0.25, [70.0, 198.0, 168.0], [88.0, 180.0, 232.0]),   // Baixo: menta → ciano
        (0.50, [82.0, 154.0, 245.0], [126.0, 122.0, 242.0]),  // Médio: azul → índigo
        (0.75, [146.0, 114.0, 245.0], [202.0, 116.0, 234.0]), // Alto: violeta → lavanda
        (1.00, [196.0, 108.0, 228.0], [242.0, 164.0, 84.0]),  // Máximo: violeta → âmbar
    ];
    const LIGHT: [(f32, [f32; 3], [f32; 3]); 5] = [
        (0.00, [112.0, 122.0, 142.0], [138.0, 148.0, 166.0]),
        (0.25, [38.0, 160.0, 134.0], [48.0, 142.0, 198.0]),
        (0.50, [48.0, 116.0, 214.0], [92.0, 88.0, 208.0]),
        (0.75, [114.0, 82.0, 214.0], [166.0, 80.0, 196.0]),
        (1.00, [162.0, 74.0, 192.0], [212.0, 126.0, 44.0]),
    ];
    let stops = if dark { &DARK } else { &LIGHT };
    let u = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (t0, l0, r0) = w[0];
        let (t1, l1, r1) = w[1];
        if u >= t0 && u <= t1 {
            let f = ((u - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
            let s = f * f * (3.0 - 2.0 * f);
            let mix = |a: [f32; 3], b: [f32; 3]| {
                Color32::from_rgb(
                    (a[0] + (b[0] - a[0]) * s).round().clamp(0.0, 255.0) as u8,
                    (a[1] + (b[1] - a[1]) * s).round().clamp(0.0, 255.0) as u8,
                    (a[2] + (b[2] - a[2]) * s).round().clamp(0.0, 255.0) as u8,
                )
            };
            return (mix(l0, l1), mix(r0, r1));
        }
    }
    let last = stops[stops.len() - 1];
    (
        Color32::from_rgb(last.1[0] as u8, last.1[1] as u8, last.1[2] as u8),
        Color32::from_rgb(last.2[0] as u8, last.2[1] as u8, last.2[2] as u8),
    )
}

/// Seletor segmentado de esforço de raciocínio: trilha com degradê sutil que muda de cor conforme
/// o nível selecionado, pílula deslizante suave e sombreamento elevado refinado.
pub(in crate::app) fn effort_segmented(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    const INSET: f32 = 3.0;
    const H: f32 = 34.0;
    if labels.is_empty() {
        return None;
    }
    let (track, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), H), Sense::hover());
    let sel = selected.min(labels.len().saturating_sub(1));
    let target_lvl = if labels.len() <= 1 {
        0.0
    } else {
        sel as f32 / (labels.len() - 1) as f32
    };
    let lvl_t = ease_to(ui.ctx(), id.with("lvl"), target_lvl, theme::MOTION_MOVE);
    let (grad_l, grad_r) = effort_gradient_pair(lvl_t, p.dark);

    let galleys: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let font = if i == sel {
                theme::medium(theme::FS_SMALL)
            } else {
                FontId::proportional(theme::FS_SMALL)
            };
            measure_text(ui.painter(), l, font)
        })
        .collect();
    let contents: Vec<f32> = galleys.iter().map(|g| g.size().x).collect();
    let spans = seg_spans(track.width(), INSET, &contents);
    let item_rect = |(left, w): (f32, f32)| {
        egui::Rect::from_min_size(
            track.min + Vec2::new(left, INSET),
            Vec2::new(w, track.height() - 2.0 * INSET),
        )
    };

    // Trilha funda com wash sutil em degradê que acompanha o nível de raciocínio.
    let track_r = theme::ROW_RADIUS;
    let pill_r = theme::ROW_RADIUS - 2;
    ui.painter().add(theme::well(track, track_r, p));
    let wash_a = if p.dark { 0.14 } else { 0.09 };
    let wash_l = grad_l.gamma_multiply(wash_a);
    let wash_r = grad_r.gamma_multiply(wash_a * 1.25);
    let clipped_track = ui.painter_at(track.shrink(1.0));
    paint_horizontal_gradient(&clipped_track, track.shrink(1.0), wash_l, wash_r);
    ui.painter().rect_stroke(
        track,
        CornerRadius::same(track_r),
        Stroke::new(
            1.0,
            p.border.lerp_to_gamma(grad_r.gamma_multiply(0.32), 0.35),
        ),
        egui::StrokeKind::Inside,
    );

    let ghosts = ui.painter().add(egui::Shape::Noop);
    if let Some(&(left, w)) = spans.get(sel) {
        let left = ease_to(ui.ctx(), id.with("l"), left, theme::MOTION_MOVE);
        let w = ease_to(ui.ctx(), id.with("w"), w, theme::MOTION_MOVE);
        let pr = item_rect((left, w));
        let cr = CornerRadius::same(pill_r);
        let shadow = egui::epaint::Shadow {
            offset: [0, 2],
            blur: 7,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 0x82 } else { 0x22 }),
        };
        ui.painter().add(shadow.as_shape(pr, cr));
        let base_fill = theme::raised_fill(p);
        ui.painter().rect_filled(pr, cr, base_fill);
        let pill_wash_a = if p.dark { 0.22 } else { 0.12 };
        let clipped_pill = ui.painter_at(pr.shrink(1.0));
        paint_horizontal_gradient(
            &clipped_pill,
            pr.shrink(1.0),
            grad_l.gamma_multiply(pill_wash_a),
            grad_r.gamma_multiply(pill_wash_a * 1.15),
        );
        ui.painter().rect_stroke(
            pr,
            cr,
            Stroke::new(
                1.0,
                p.border.lerp_to_gamma(grad_r.gamma_multiply(0.55), 0.55),
            ),
            egui::StrokeKind::Inside,
        );
        if p.dark {
            let inset = f32::from(pill_r);
            ui.painter().line_segment(
                [
                    egui::pos2(pr.left() + inset, pr.top() + 1.0),
                    egui::pos2(pr.right() - inset, pr.top() + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(0x1c)),
            );
        }
    }

    let mut clicked = None;
    let mut under = Vec::new();
    for (i, &span) in spans.iter().enumerate() {
        let r = item_rect(span);
        let resp = ui.interact(r, id.with(i), Sense::click());
        let on = i == sel;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, labels[i])
        });
        if resp.clicked() && !on {
            clicked = Some(i);
        }
        let h = anim(ui, resp.id.with("hover"), resp.hovered());
        if !on {
            let fill = seg_ghost(p, h, resp.is_pointer_button_down_on());
            if fill.a() > 0 {
                under.push(egui::Shape::rect_filled(
                    pressed(ui, &resp, r),
                    CornerRadius::same(pill_r),
                    fill,
                ));
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        let color = if on {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, h)
        };
        let at = r.center().x - contents[i] / 2.0;
        galley_mid_y(ui.painter(), at, r.center().y, galleys[i].clone(), color);
        focus_ring(ui, &resp, r, pill_r, p);
    }
    ui.painter().set(ghosts, egui::Shape::Vec(under));
    clicked
}

/// Controle segmentado dos menus: cada segmento do tamanho do texto (com a sobra dividida por
/// igual) e uma pastilha que desliza até o escolhido. `mark_w` > 0 reserva uma marca antes do
/// texto, desenhada por `mark(painter, caixa, índice, cor)`. Devolve o índice clicado.
pub(in crate::app) fn fit_segmented(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    labels: &[&str],
    selected: usize,
    mark_w: f32,
    mark: impl Fn(&egui::Painter, egui::Rect, usize, Color32),
) -> Option<usize> {
    const INSET: f32 = 3.0;
    const H: f32 = 32.0;
    if labels.is_empty() {
        return None;
    }
    let (track, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), H), Sense::hover());
    let font = FontId::proportional(theme::FS_SMALL);
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| measure_text(ui.painter(), l, font.clone()))
        .collect();
    let lead = if mark_w > 0.0 { mark_w + 6.0 } else { 0.0 };
    let contents: Vec<f32> = galleys.iter().map(|g| lead + g.size().x).collect();
    let spans = seg_spans(track.width(), INSET, &contents);
    segmented_core(
        ui,
        p,
        SegTrack {
            id,
            rect: track,
            track_radius: theme::ROW_RADIUS,
            pill_radius: theme::ROW_RADIUS - 2,
            inset: INSET,
            selected,
            hover_cursor: false,
        },
        &spans,
        |i| labels[i].to_owned(),
        |_| None,
        |ui, i, r, on, h| {
            let color = if on {
                p.ink
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            };
            let mut at = r.center().x - contents[i] / 2.0;
            if mark_w > 0.0 {
                mark(
                    ui.painter(),
                    egui::Rect::from_min_size(
                        egui::pos2(at, r.center().y - mark_w / 2.0),
                        Vec2::splat(mark_w),
                    ),
                    i,
                    color,
                );
                at += lead;
            }
            galley_mid_y(ui.painter(), at, r.center().y, galleys[i].clone(), color);
        },
    )
}

/// Ícone da interface. Os nomes curtos ("＋", "⌕"…) apontam para ícones Lucide (traço fino,
/// cantos arredondados), desenhados pela fonte de ícones embutida; o centro do ícone fica no
/// A linha de quem respondeu, embaixo do balão do pedido.
pub(in crate::app) const MODEL_ROW_H: f32 = 24.0;
/// Vão entre as ações da mensagem (editar, voltar, copiar) e a largura que as três ocupam.
pub(in crate::app) const MSG_ACTIONS_GAP: f32 = 2.0;
pub(in crate::app) const MSG_ACTIONS_W: f32 = 3.0 * 24.0 + 2.0 * MSG_ACTIONS_GAP;

/// Recuo do conteúdo das linhas da sidebar: tudo começa na mesma vertical.
pub(in crate::app) const ROW_PAD: f32 = 10.0;
/// Margem acima da faixa de ações da sidebar e do cabeçalho da conversa (menor sob a barra de
/// título do macOS, que já dá o respiro).
pub(in crate::app) const SIDEBAR_PAD_TOP: i8 = if theme::TITLEBAR_PX > 0.0 { 6 } else { 10 };
/// Largura do trilho que fica no lugar da sidebar recolhida e o lado da placa de cada projeto.
pub(in crate::app) const RAIL_W: f32 = 48.0;
pub(in crate::app) const RAIL_TILE: f32 = 22.0;
/// Rodapé da sidebar: a linha da conta mais o fio acima dela.
pub(in crate::app) const SIDEBAR_FOOT_H: f32 = theme::ROW_H + theme::SPACE_XS;
/// Raio do disco com as iniciais na linha da conta.
pub(in crate::app) const ACCOUNT_DISC_R: f32 = 9.0;
/// Corpo das iniciais dentro do disco da conta.
pub(in crate::app) const ACCOUNT_INITIALS_FS: f32 = 9.5;
/// Linha de sessão com segunda linha (trecho da busca ou o ajuste "Linhas da sessão").
pub(in crate::app) const SESSION_ROW_TWO: f32 = 38.0;

/// Altura da linha de sessão na sidebar; a densidade compacta tira um passo da escala de cada linha.
pub(in crate::app) fn session_row_h(two_lines: bool, compact: bool) -> f32 {
    let h = if two_lines {
        SESSION_ROW_TWO
    } else {
        theme::LIST_ROW
    };
    if compact { h - theme::SPACE_XXS } else { h }
}

/// Altura máxima do texto de um pedido do agente (preso acima do campo) antes de rolar.
pub(in crate::app) const ASK_TEXT_MAX_H: f32 = 180.0;
/// Altura das linhas do cartão de comandos em segundo plano (título e cada comando).
pub(in crate::app) const JOB_ROW_H: f32 = 24.0;

/// Largura da coluna da conversa numa área de largura `full`. Com as colunas laterais deslizando
/// (`pending` px ainda a ceder), vale a largura de "tudo aberto": só a margem muda a cada quadro,
/// e as linhas do texto são quebradas uma vez em vez de em todo quadro do deslize.
pub(in crate::app) fn chat_col(full: f32, pending: f32) -> f32 {
    let col = |w: f32| (w - 48.0).min(theme::TRANSCRIPT_MAX);
    col(full).min(col(full - pending.max(0.0)).max(theme::CHAT_MIN - 48.0))
}

/// Altura do degradê nas pontas das áreas grandes que rolam.
pub(in crate::app) const BIG_FADE: f32 = 32.0;

/// Vão do ponto de cor do projeto até o nome dele (o ponto mais o respiro).
pub(in crate::app) const PROJECT_DOT_W: f32 = 14.0;
/// Onde começa o título de uma sessão na sidebar: embaixo do nome do projeto dela.
pub(in crate::app) const SESSION_X: f32 = ROW_PAD + PROJECT_DOT_W;

/// O tom do projeto: vem da pasta, que não muda quando o projeto é renomeado.
pub(in crate::app) fn project_tone(proj: &Project, p: &Palette) -> Color32 {
    theme::hue(theme::tag_hue(&proj.path.to_string_lossy()), p)
}

/// avisos que surgem sem a pessoa pedir. Não ocupa espaço nem desenha nada.
pub(in crate::app) fn announce(ui: &mut Ui, id: Id, text: &str) {
    let resp = ui.interact(
        egui::Rect::from_min_size(ui.cursor().min, Vec2::ZERO),
        id,
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, text));
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_live(egui::accesskit::Live::Polite));
}

pub(in crate::app) fn icon_button(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
) -> egui::Response {
    icon_toggle(ui, glyph, tip, p, false)
}

/// Botão de ícone; `active` deixa o fundo de seleção (ex.: painel do projeto aberto).
pub(in crate::app) fn icon_toggle(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    p: &Palette,
    active: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), Sense::click());
    ax_sel(&resp, active, tip);
    let h = hover_anim(ui, &resp);
    let active_t = anim(ui, resp.id.with("active"), active);
    let fill = toggle_fill(&resp, p, h, active_t);
    if fill.a() > 0 {
        rect_fill(
            ui.painter(),
            pressed(ui, &resp, r),
            theme::BUTTON_RADIUS,
            fill,
        );
    }
    paint_check_or_icon(
        ui,
        &resp,
        r.center(),
        glyph,
        None,
        p.text2.lerp_to_gamma(p.ink, active_t.max(h)),
        p.success,
    );
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Filtro em pílula (busca da sidebar): contorno quando desligado, fundo marcado quando ligado.
pub(in crate::app) fn filter_chip(
    ui: &mut Ui,
    label: &str,
    on: bool,
    p: &Palette,
) -> egui::Response {
    let galley = measure_text(ui.painter(), label, FontId::proportional(theme::FS_SMALL));
    let (r, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let h = hover_anim(ui, &resp);
    let on_t = anim(ui, resp.id.with("on"), on);
    let fill = toggle_fill(&resp, p, h, on_t);
    let stroke = Stroke::new(1.0, p.control_border.lerp_to_gamma(p.text2, on_t));
    rect_box(
        ui.painter(),
        pressed(ui, &resp, r),
        theme::RADIUS_FULL,
        fill,
        stroke,
    );
    let color = p.text2.lerp_to_gamma(p.ink, on_t.max(h));
    ui.painter()
        .galley(r.center() - galley.size() / 2.0, galley, color);
    focus_ring(ui, &resp, r, 12, p);
    hand(resp)
}

/// Linha de ação sem marcador de seleção: o chamador desenha um marcador único que desliza
/// entre as linhas ativas.
pub(in crate::app) fn sidebar_item(
    ui: &mut Ui,
    glyph: &str,
    label: &str,
    p: &Palette,
    active: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    ax_sel(&resp, active, label);
    let h = hover_anim(ui, &resp);
    let sel = anim(ui, resp.id.with("sel"), active);
    let bg = if resp.is_pointer_button_down_on() && !active {
        p.border
    } else {
        // Sobre o fundo do diálogo, o cinza de passar o mouse do app quase não aparece.
        p.border.gamma_multiply(0.8 * h * (1.0 - sel))
    };
    if bg.a() > 0 {
        rect_fill(ui.painter(), r, theme::ROW_RADIUS, bg);
    }
    let ir = egui::Rect::from_center_size(
        r.left_center() + Vec2::new(ROW_PAD + 7.0, 0.0),
        Vec2::splat(18.0),
    );
    // Com o marcador deslizante (abas das Configurações), a aba escolhida ganha o nome em peso médio.
    let icon = p.text2.lerp_to_gamma(p.ink, h.max(sel));
    let font = if active {
        theme::medium(theme::FS_UI)
    } else {
        FontId::proportional(theme::FS_UI)
    };
    paint_glyph(ui.painter(), ir, glyph, icon);
    paint_text(
        ui.painter(),
        r.left_center() + Vec2::new(ROW_PAD + 22.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        p.ink,
    );
    focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    resp
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    /// Ação principal: fundo cheio na cor do texto.
    Primary,
    /// Ação principal contida (ex.: cartões de erro no escuro): elevada com contorno forte no escuro,
    /// preenchimento escuro no claro, evitando clarão branco excessivo.
    Soft,
    /// Ação secundária: contorno, fundo só ao passar o mouse.
    Secondary,
    /// Ação que apaga ou encerra algo.
    Danger,
    /// Sem contorno: só texto, com fundo ao passar o mouse.
    Ghost,
    /// Ação destrutiva discreta (Remover, Desconectar): texto apagado que fica vermelho ao passar
    /// o mouse. A confirmação vem depois, num diálogo ou num botão `Danger`.
    Quiet,
}

/// Botão de texto do app. Todos têm a mesma altura (34 px; 28 px no `small`), o mesmo raio e a
/// mesma resposta ao mouse: a cor muda suavemente ao passar, escurece ao pressionar e ganha um
/// anel quando está com o foco do teclado.
#[derive(Clone, Copy)]
pub(in crate::app) struct Btn<'a> {
    pub(in crate::app) label: &'a str,
    pub(in crate::app) kind: Kind,
    pub(in crate::app) small: bool,
    pub(in crate::app) selected: bool,
    pub(in crate::app) min: Vec2,
    /// Ícone antes do texto (chip do modo, seletor de projeto).
    pub(in crate::app) icon: Option<(&'static str, Color32)>,
    /// Seta no fim que vira para cima enquanto o menu do botão está aberto.
    pub(in crate::app) chevron: bool,
    /// Barrinhas de nível depois do texto: (acesas, total). O esforço no chip do modelo.
    pub(in crate::app) bars: Option<(usize, usize)>,
    /// Desligado: apagado e sem clique (ex.: "Criar projeto" antes de escolher a pasta).
    pub(in crate::app) enabled: bool,
    /// Raio customizado opcional (usa `theme::BUTTON_RADIUS` quando `None`).
    pub(in crate::app) radius: Option<u8>,
}

/// Tamanho do ícone antes do texto e o vão até ele.
pub(in crate::app) const ICON: f32 = 14.0;
pub(in crate::app) const ICON_GAP: f32 = 6.0;

impl<'a> Btn<'a> {
    pub(in crate::app) fn new(label: &'a str, kind: Kind) -> Self {
        Btn {
            label,
            kind,
            small: false,
            selected: false,
            min: Vec2::new(0.0, theme::BUTTON_HEIGHT),
            icon: None,
            chevron: false,
            bars: None,
            enabled: true,
            radius: None,
        }
    }

    pub(in crate::app) fn small(mut self) -> Self {
        self.small = true;
        self.min.y = theme::BUTTON_HEIGHT_SM;
        self
    }

    /// Marcado (aba escolhida). Hoje só os testes usam; os chips marcam sozinhos com o menu aberto.
    #[cfg(test)]
    pub(in crate::app) fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    pub(in crate::app) fn icon(mut self, glyph: &'static str, color: Color32) -> Self {
        self.icon = Some((glyph, color));
        self
    }

    pub(in crate::app) fn chevron(mut self) -> Self {
        self.chevron = true;
        self
    }

    pub(in crate::app) fn bars(mut self, lit: usize, total: usize) -> Self {
        self.bars = (total > 0).then_some((lit.min(total), total));
        self
    }

    pub(in crate::app) fn height(mut self, h: f32) -> Self {
        self.min.y = h;
        self
    }

    pub(in crate::app) fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub(in crate::app) fn radius(mut self, radius: u8) -> Self {
        self.radius = Some(radius);
        self
    }

    /// Largura do conteúdo: o ícone (se houver), o texto e a seta.
    pub(in crate::app) fn content_w(&self, galley: &egui::Galley) -> f32 {
        galley.size().x
            + if self.icon.is_some() {
                ICON + ICON_GAP
            } else {
                0.0
            }
            + if self.chevron {
                CHEVRON_GAP + CHEVRON_W
            } else {
                0.0
            }
            + self.bars.map_or(0.0, |(_, n)| BARS_GAP + bars_w(n))
    }

    pub(in crate::app) fn galley(&self, ui: &Ui) -> std::sync::Arc<egui::Galley> {
        // Botões de ação em peso médio; os chips (com seta de menu) ficam no peso normal.
        let size = if self.small {
            theme::FS_SMALL
        } else {
            theme::FS_UI
        };
        let font = if self.chevron {
            FontId::proportional(size)
        } else {
            theme::medium(size)
        };
        measure_text(ui.painter(), self.label, font)
    }

    pub(in crate::app) fn size(&self, galley: &egui::Galley) -> Vec2 {
        let pad = if self.small { 10.0 } else { 14.0 };
        // Com seta, o lado dela fica mais curto: o vazio da seta já faz o respiro.
        let right = if self.chevron { pad - 3.0 } else { pad };
        Vec2::new(
            (self.content_w(galley) + pad + right)
                .ceil()
                .max(self.min.x),
            self.min.y,
        )
    }

    /// Largura que o botão vai ocupar (para reservar espaço ao lado de um campo).
    pub(in crate::app) fn width(&self, ui: &Ui) -> f32 {
        self.size(&self.galley(ui)).x
    }

    /// Fundo, contorno e texto para o estado dado (`h`: mouse em cima, 0→1).
    pub(in crate::app) fn colors(
        &self,
        p: &Palette,
        h: f32,
        down: bool,
    ) -> (Color32, Color32, Color32) {
        let h = if down { 1.0 } else { h };
        match self.kind {
            Kind::Soft if p.dark => (
                theme::raised_fill(p)
                    .lerp_to_gamma(p.ink, if down { 0.22 } else { 0.12 + 0.07 * h }),
                p.border_strong.lerp_to_gamma(p.ink, 0.24 + 0.18 * h),
                p.ink,
            ),
            Kind::Primary | Kind::Soft => (
                p.ink
                    .lerp_to_gamma(p.page, if down { 0.26 } else { 0.14 * h }),
                Color32::TRANSPARENT,
                p.page,
            ),
            Kind::Danger => (
                p.danger
                    .lerp_to_gamma(p.ink, if down { 0.24 } else { 0.12 * h }),
                Color32::TRANSPARENT,
                if p.dark { p.page } else { Color32::WHITE },
            ),
            Kind::Quiet => (
                p.danger.gamma_multiply(if down { 0.18 } else { 0.10 * h }),
                Color32::TRANSPARENT,
                p.text3.lerp_to_gamma(p.danger, h),
            ),
            Kind::Secondary | Kind::Ghost => {
                let fill = if self.selected {
                    p.highlight
                        .lerp_to_gamma(p.ink, if down { 0.12 } else { 0.06 * h })
                } else if down {
                    p.border
                } else {
                    // Mais forte que o cinza de passar o mouse das linhas: sobre os cartões, o
                    // botão precisa mostrar que vai responder.
                    p.border.gamma_multiply(0.75 * h)
                };
                let stroke = if self.kind == Kind::Ghost {
                    Color32::TRANSPARENT
                } else {
                    p.control_border.lerp_to_gamma(p.text3, 0.35 * h)
                };
                // Secundário com texto cheio (não parece desligado); o fantasma fica mais apagado.
                let text = if self.selected || self.kind == Kind::Secondary {
                    p.ink
                } else {
                    p.text2.lerp_to_gamma(p.ink, h)
                };
                (fill, stroke, text)
            }
        }
    }

    pub(in crate::app) fn show(mut self, ui: &mut Ui, p: &Palette) -> egui::Response {
        let galley = self.galley(ui);
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (r, resp) = ui.allocate_exact_size(self.size(&galley), sense);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, self.enabled, self.selected, self.label)
        });
        if ui.is_rect_visible(r) {
            child_in(ui, r, *ui.layout(), |ui| {
                // Principal ou de apagar desligado: fundo neutro e texto apagado, legível (a 40% de
                // opacidade o texto branco some no cinza). Os outros só esmaecem.
                let solid = matches!(self.kind, Kind::Primary | Kind::Danger);
                if !self.enabled {
                    if !solid {
                        ui.multiply_opacity(0.45);
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                    }
                }
                // Menu do botão aberto: fica marcado e a seta vira para cima.
                let open = self.chevron
                    && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
                let open_t = anim(ui, resp.id.with("open"), open);
                self.selected |= open;
                let h = anim(ui, resp.id.with("hover"), self.enabled && resp.hovered());
                let (mut fill, mut stroke, mut text) =
                    self.colors(p, h, self.enabled && resp.is_pointer_button_down_on());
                if !self.enabled && solid {
                    (fill, stroke, text) = disabled_solid(p);
                }
                let rad = self.radius.unwrap_or(theme::BUTTON_RADIUS);
                rect_box(
                    ui.painter(),
                    pressed(ui, &resp, r),
                    rad,
                    fill,
                    Stroke::new(1.0, stroke),
                );
                let pad = if self.small { 10.0 } else { 14.0 };
                let mut x = if self.chevron {
                    r.left() + pad
                } else {
                    r.center().x - self.content_w(&galley) / 2.0
                };
                if let Some((glyph, color)) = self.icon {
                    let at = egui::pos2(x + ICON / 2.0, r.center().y);
                    paint_check_or_icon(ui, &resp, at, glyph, Some(ICON), color, p.success);
                    x += ICON + ICON_GAP;
                }
                let mut end = x + galley.size().x;
                galley_mid_y(ui.painter(), x, r.center().y, galley, text);
                if let Some((lit, n)) = self.bars {
                    paint_bars(
                        ui.painter(),
                        egui::pos2(end + BARS_GAP, r.center().y),
                        lit,
                        n,
                        p.text2.lerp_to_gamma(p.ink, h),
                        p.border_strong,
                    );
                    end += BARS_GAP + bars_w(n);
                }
                if self.chevron {
                    let c = egui::pos2(end + CHEVRON_GAP + CHEVRON_W / 2.0, r.center().y);
                    paint_flip_chevron(
                        ui.painter(),
                        c,
                        open_t,
                        p.text3.lerp_to_gamma(text, 0.5 * h),
                    );
                }
                focus_ring(ui, &resp, r, rad, p);
            });
        }
        resp
    }
}

/// O que vem antes do nome numa linha de lista: um ícone, a seta da pasta ou o código do git colorido.
pub(in crate::app) enum Lead<'a> {
    Icon(&'a str),
    /// Pasta: a seta, que gira ao abrir. Ocupa a coluna do ícone dos arquivos.
    Folder {
        open: bool,
    },
    /// Ícone na cor do tipo de arquivo.
    Tinted(&'a str, Color32),
    Code(&'a str, Color32),
}

/// Ícone do arquivo no painel do projeto, conforme a extensão.
pub(in crate::app) fn ws_file_icon(name: &str) -> &'static str {
    ext_meta(&lower_ext(Path::new(name))).1
}

/// O tom do tipo de arquivo (um dos oito da paleta), para o ícone dele no painel. None nos tipos
/// sem tom próprio, que ficam na cor do texto.
pub(in crate::app) fn ws_file_tone(name: &str, p: &Palette) -> Option<Color32> {
    ext_meta(&lower_ext(Path::new(name)))
        .2
        .map(|n| theme::hue(n, p))
}

/// O que vem antes do nome de um arquivo no painel: o ícone, na cor do tipo quando ele tem uma.
pub(in crate::app) fn ws_file_lead<'a>(name: &str, p: &Palette) -> Lead<'a> {
    let icon = ws_file_icon(name);
    match ws_file_tone(name, p) {
        Some(c) => Lead::Tinted(icon, c),
        None => Lead::Icon(icon),
    }
}

/// Caixa de filtro compacto compartilhada entre as abas Arquivos e Mudanças.
pub(in crate::app) fn ws_filter_box(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    query: &mut String,
    hint: &str,
    focus: bool,
) {
    let focused = ui.memory(|m| m.has_focus(id));
    let focus_t = anim(ui, id.with("focus"), focused);
    let border_c = p
        .border
        .lerp_to_gamma(p.accent.gamma_multiply(0.78), focus_t);
    let fill = if p.dark {
        p.surface.lerp_to_gamma(p.raised, 0.55 + 0.45 * focus_t)
    } else {
        p.raised
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border_c))
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .inner_margin(Margin {
            left: 8,
            right: 4,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (ir, _) = ui.allocate_exact_size(
                    Vec2::new(13.0, theme::BUTTON_HEIGHT_SM - 2.0),
                    Sense::hover(),
                );
                paint_icon(
                    ui.painter(),
                    ir.center(),
                    "⌕",
                    13.0,
                    p.text3.lerp_to_gamma(p.ink, focus_t),
                );
                let clear_w = if query.is_empty() { 4.0 } else { 26.0 };
                let edit = ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .hint_text(
                            RichText::new(hint)
                                .font(FontId::proportional(theme::FS_SMALL))
                                .color(p.text3),
                        )
                        .frame(egui::Frame::NONE)
                        .desired_width((ui.available_width() - clear_w).max(40.0))
                        .min_size(Vec2::new(0.0, theme::BUTTON_HEIGHT_SM - 2.0))
                        .font(FontId::proportional(theme::FS_SMALL))
                        .align(egui::Align2::LEFT_CENTER),
                );
                if focus {
                    edit.request_focus();
                }
                if !query.is_empty() && icon_button(ui, "✕", "Limpar filtro", p).clicked() {
                    query.clear();
                }
            });
        });
    if focus_t > 0.02 {
        ui.painter().rect_stroke(
            resp.response.rect.expand(1.5),
            CornerRadius::same(theme::ROW_RADIUS + 1),
            Stroke::new(1.5, p.accent.gamma_multiply(0.18 * focus_t)),
            egui::StrokeKind::Outside,
        );
    }
}

/// Divisória arrastável do painel dividido do projeto (duplo clique restaura 36%).
pub(in crate::app) fn ws_split_handle(
    ui: &mut Ui,
    p: &Palette,
    h: f32,
    left_w: f32,
    total: f32,
    frac: &mut f32,
) {
    let (sep, drag) = ui.allocate_exact_size(Vec2::new(9.0, h), Sense::click_and_drag());
    let active = drag.hovered() || drag.dragged();
    let t = anim(ui, drag.id.with("act"), active);
    let line_c = p.border.lerp_to_gamma(p.accent.gamma_multiply(0.75), t);
    ui.painter()
        .vline(sep.center().x, sep.y_range(), Stroke::new(1.0 + t, line_c));
    if t > 0.02 {
        let pill = egui::Rect::from_center_size(sep.center(), Vec2::new(3.0, 26.0));
        rect_fill(
            ui.painter(),
            pill,
            theme::RADIUS_FULL,
            p.accent.gamma_multiply(0.65 * t),
        );
    }
    if drag.hovered() || drag.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if drag.dragged() {
        *frac = ((left_w + drag.drag_delta().x) / total).clamp(0.22, 0.60);
    }
    if drag.double_clicked() {
        *frac = 0.36;
    }
    let _ = drag.on_hover_text("Arraste para ajustar · duplo clique para restaurar");
}

/// Linha que abre e fecha um detalhe: a seta e o rótulo. O estado mora na memória do egui e
/// começa fechado. Devolve se está aberto.
pub(in crate::app) fn details_toggle(ui: &mut Ui, p: &Palette, id: Id, label: &str) -> bool {
    const TEXT_X: f32 = 18.0;
    let mut open = temp_flag(ui, id);
    let galley = measure_text(ui.painter(), label, FontId::proportional(theme::FS_CAPTION));
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(TEXT_X + galley.size().x + theme::SPACE_S, 20.0),
        Sense::click(),
    );
    ax_sel(&resp, open, label);
    if resp.clicked() {
        open = !open;
        set_temp(ui.ctx(), id, open);
    }
    let c = p
        .text3
        .lerp_to_gamma(p.ink, anim(ui, id.with("hover"), resp.hovered()));
    paint_chevron(
        ui.painter(),
        r.left_center() + Vec2::new(7.0, 0.0),
        anim(ui, id.with("seta"), open),
        c,
    );
    galley_mid_y(ui.painter(), r.left() + TEXT_X, r.center().y, galley, c);
    focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    hand(resp);
    open
}

/// O que o cabeçalho do terminal pede ao shell da aba ativa.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum TermHead {
    Send,
    Copy,
    Clear,
    Restart,
}

/// Uma aba de terminal: o ponto do estado do shell, o nome e, havendo mais de uma, o × de fechar.
/// Devolve (escolhida, fechada).
pub(in crate::app) fn term_tab(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    alive: bool,
    selected: bool,
    closable: bool,
) -> (bool, bool) {
    const H: f32 = theme::BUTTON_HEIGHT_SM;
    const DOT: f32 = 6.0;
    const CLOSE: f32 = 22.0;
    let font = if selected {
        theme::medium(theme::FS_SMALL)
    } else {
        FontId::proportional(theme::FS_SMALL)
    };
    let galley = measure_text(ui.painter(), label, font);
    let close_w = if closable { CLOSE } else { theme::SPACE_M };
    let text_x = theme::SPACE_M + DOT + theme::SPACE_S + 2.0;
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(text_x + galley.size().x + theme::SPACE_XS + close_w, H),
        Sense::click(),
    );
    ax_sel(&resp, selected, label);
    let h = hover_anim(ui, &resp);
    if selected {
        ui.painter().extend(theme::raised(r, theme::RADIUS_S, p));
    } else if h > 0.01 {
        rect_box(
            ui.painter(),
            pressed(ui, &resp, r),
            theme::RADIUS_S,
            p.hover.gamma_multiply(h),
            Stroke::new(1.0, p.border.gamma_multiply(0.7 * h)),
        );
    }
    let dot_c = egui::pos2(r.left() + theme::SPACE_M + DOT / 2.0, r.center().y);
    if alive {
        ui.painter()
            .circle_filled(dot_c, DOT / 2.0 + 2.2, p.success.gamma_multiply(0.22));
    }
    ui.painter()
        .circle_filled(dot_c, DOT / 2.0, if alive { p.success } else { p.text3 });
    galley_mid_y(
        ui.painter(),
        r.left() + text_x,
        r.center().y,
        galley,
        if selected {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, h)
        },
    );
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    let x = egui::Rect::from_center_size(
        egui::pos2(r.right() - theme::SPACE_XXS - CLOSE / 2.0, r.center().y),
        Vec2::splat(CLOSE),
    );
    let closed = closable
        && row_action(
            ui,
            p,
            x,
            resp.id.with("fechar"),
            "✕",
            "Fechar este terminal",
            selected || resp.hovered(),
        )
        .clicked();
    let tip = if alive {
        "Shell em execução"
    } else {
        "Shell encerrado"
    };
    (hand(resp).on_hover_text(tip).clicked(), closed)
}

/// Ação pintada sobre a linha de uma lista, à direita. Só aparece com a linha em uso (`shown`),
/// mas existe sempre: o teclado chega nela e, com o foco, ela se mostra.
pub(in crate::app) fn row_action(
    ui: &mut Ui,
    p: &Palette,
    r: egui::Rect,
    id: Id,
    glyph: &str,
    tip: &str,
    shown: bool,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    ax_btn(&resp, tip);
    let vis = anim(ui, id.with("vis"), shown || resp.has_focus());
    if vis > 0.02 {
        let h = anim(ui, id.with("hover"), resp.hovered());
        rect_fill(
            ui.painter(),
            pressed(ui, &resp, r),
            theme::RADIUS_XS,
            p.border.gamma_multiply(h * vis),
        );
        paint_glyph(
            ui.painter(),
            r,
            glyph,
            p.text2.lerp_to_gamma(p.ink, h).gamma_multiply(vis),
        );
        focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    }
    hand(resp).on_hover_text(tip)
}

/// O segundo clique de uma ação destrutiva da linha: a pergunta, em vermelho, no lugar do ícone.
pub(in crate::app) fn row_confirm(
    ui: &mut Ui,
    p: &Palette,
    r: egui::Rect,
    id: Id,
    label: &str,
    tip: &str,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    ax_btn(&resp, label);
    let r = r.shrink2(Vec2::new(0.0, 2.0));
    rect_box(
        ui.painter(),
        r,
        theme::RADIUS_XS,
        p.danger
            .gamma_multiply(if resp.hovered() { 0.24 } else { 0.14 }),
        Stroke::new(1.0, p.danger.gamma_multiply(0.5)),
    );
    paint_text(
        ui.painter(),
        r.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(theme::FS_CAPTION),
        p.danger,
    );
    focus_ring(ui, &resp, r, theme::RADIUS_XS, p);
    hand(resp).on_hover_text(tip)
}

pub(in crate::app) const DISCARD_ASK: &str = "Reverter?";
/// A barra do commit: cabeçalho sutil + linha do campo e botão, com borda e respiro interno.
pub(in crate::app) const COMMIT_BAR_H: f32 = theme::BUTTON_HEIGHT_SM + 34.0;
pub(in crate::app) const WS_ROW_H: f32 = 25.0;
/// Onde o nome começa, depois do ícone de 16.
pub(in crate::app) const WS_ROW_TEXT_X: f32 = 16.0 + theme::SPACE_S;

/// Linha das listas do painel do projeto (arquivos, mudanças): reserva margem opcional à direita
/// (`trail`) para marcadores git, opcionalmente destaca a busca (`query`) e corta caminhos no meio.
/// `tint` pinta o nome (o arquivo mudado, na cor da letra do git).
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn list_row_with(
    ui: &mut Ui,
    p: &Palette,
    indent: f32,
    lead: Lead,
    text: &str,
    query: Option<&str>,
    middle_path: bool,
    trail: f32,
    selected: bool,
    tint: Option<Color32>,
) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), WS_ROW_H), Sense::click());
    ax_sel(&resp, selected, text);
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let h = hover_anim(ui, &resp);
    let bg = if selected {
        p.highlight
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        rect_fill(ui.painter(), r, theme::RADIUS_S, bg);
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(r.left() + 1.5, r.top() + 5.0),
            Vec2::new(2.5, (r.height() - 10.0).max(6.0)),
        );
        rect_fill(
            ui.painter(),
            bar,
            theme::RADIUS_FULL,
            tint.unwrap_or(p.accent),
        );
    }
    let x = r.left() + theme::SPACE_M + indent;
    let color = tint.unwrap_or_else(|| {
        if selected {
            p.ink
        } else {
            p.text2.lerp_to_gamma(p.ink, h)
        }
    });
    let lead_at = egui::pos2(x + 8.0, r.center().y);
    let lead_rect = egui::Rect::from_center_size(lead_at, Vec2::splat(16.0));
    let mut text_offset = WS_ROW_TEXT_X;
    match lead {
        Lead::Icon(g) => paint_glyph(ui.painter(), lead_rect, g, color),
        Lead::Tinted(g, c) => paint_glyph(ui.painter(), lead_rect, g, c),
        Lead::Folder { open } => {
            let open_t = anim(ui, resp.id.with("aberta"), open);
            paint_chevron(
                ui.painter(),
                egui::pos2(x + 5.0, r.center().y),
                open_t,
                p.text3.lerp_to_gamma(p.text2, h),
            );
            let folder_c = p
                .text3
                .lerp_to_gamma(theme::hue(5, p), 0.35 + 0.35 * open_t);
            paint_icon(
                ui.painter(),
                egui::pos2(x + 20.0, r.center().y),
                if open { "📂" } else { "📁" },
                13.5,
                folder_c,
            );
            text_offset = 32.0;
        }
        Lead::Code(code, c) => {
            let pill = egui::Rect::from_center_size(lead_at, Vec2::new(17.0, 16.0));
            rect_box(
                ui.painter(),
                pill,
                theme::RADIUS_XS,
                c.gamma_multiply(0.14),
                Stroke::new(1.0, c.gamma_multiply(0.32)),
            );
            paint_text(
                ui.painter(),
                pill.center(),
                egui::Align2::CENTER_CENTER,
                code,
                FontId::monospace(theme::MONO_SMALL),
                c,
            );
        }
    }
    let font = if selected {
        theme::medium(theme::FS_SMALL)
    } else {
        FontId::proportional(theme::FS_SMALL)
    };
    let max_w = (r.right() - theme::SPACE_M - trail - (x + text_offset)).max(24.0);
    let pos = egui::pos2(x + text_offset, r.center().y);
    let shown: std::borrow::Cow<'_, str> = if middle_path {
        std::borrow::Cow::Owned(elide_path(text, |t| {
            plain_width(ui.painter(), t, font.clone()) <= max_w
        }))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    if let Some(q) = query.filter(|s| !s.is_empty()) {
        paint_match(
            ui.painter(),
            pos,
            &shown,
            q,
            font,
            color,
            search_mark(p),
            max_w,
        );
    } else {
        paint_elided(ui.painter(), pos, &shown, font, color, max_w);
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    hand(resp)
}

/// Texto de uma linha, cortado com "…" na largura dada (medida real, não estimada).
/// Botão redondo do campo de mensagem (enviar / parar), com transição suave entre seta e parada.
pub(in crate::app) fn send_stop_button(
    ui: &mut Ui,
    id: Id,
    running: bool,
    enabled: bool,
    secondary: bool,
    tip: &str,
    p: &Palette,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let resp = if enabled {
        hand(resp)
    } else if resp.hovered() {
        resp.on_hover_cursor(egui::CursorIcon::NotAllowed)
    } else {
        resp
    };
    let reduce = motion(ui.ctx(), 1.0) <= 0.0;
    let on = anim(ui, id.with("on"), enabled);
    let h = anim(ui, id.with("hover"), enabled && resp.hovered());
    let press = if reduce {
        0.0
    } else {
        anim(
            ui,
            id.with("press"),
            enabled && resp.is_pointer_button_down_on(),
        )
    };
    let run_t = ease_to(
        ui.ctx(),
        id.with("run"),
        if running { 1.0 } else { 0.0 },
        theme::MOTION_FAST,
    );
    let lift = if reduce { 0.0 } else { 0.4 * h };
    let radius = theme::CONTROL_H / 2.0 + lift - 1.2 * press;
    if secondary {
        let fill = p
            .surface
            .lerp_to_gamma(p.hover, h)
            .lerp_to_gamma(p.highlight, press);
        ui.painter()
            .circle(r.center(), radius, fill, Stroke::new(1.0, p.border_strong));
    } else {
        let off = p.ink.gamma_multiply(if p.dark { 0.09 } else { 0.07 });
        let ready = p
            .ink
            .lerp_to_gamma(p.page, 0.14 * h)
            .lerp_to_gamma(p.page, 0.24 * press);
        let border = if !enabled {
            Stroke::new(1.0, p.border.gamma_multiply(1.0 - on))
        } else {
            Stroke::NONE
        };
        ui.painter()
            .circle(r.center(), radius, off.lerp_to_gamma(ready, on), border);
    }
    let fg = if secondary {
        p.ink
    } else {
        p.text3.lerp_to_gamma(p.page, on)
    };
    if run_t < 0.999 {
        let hover_nudge = if reduce || running || !enabled {
            0.0
        } else {
            -0.8 * h
        };
        let dy = if reduce {
            0.0
        } else {
            -2.0 * run_t + hover_nudge
        };
        paint_glyph(
            ui.painter(),
            r.translate(Vec2::new(0.0, dy)),
            "↑",
            fg.gamma_multiply(1.0 - run_t),
        );
    }
    if run_t > 0.001 {
        let s = if reduce { 1.0 } else { 0.8 + 0.2 * run_t };
        let sq_r = egui::Rect::from_center_size(r.center(), r.size() * s);
        paint_glyph(ui.painter(), sq_r, "■", fg.gamma_multiply(run_t));
    }
    if resp.has_focus() {
        ui.painter()
            .circle_stroke(r.center(), radius + 3.0, Stroke::new(1.5, p.accent));
    }
    resp.on_hover_text(tip)
}
