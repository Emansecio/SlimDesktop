use crate::app::*;

#[inline]
pub(in crate::app) fn rect_fill(painter: &egui::Painter, r: egui::Rect, radius: u8, fill: Color32) {
    painter.rect_filled(r, CornerRadius::same(radius), fill);
}

#[inline]
pub(in crate::app) fn rect_box(
    pt: &egui::Painter,
    r: egui::Rect,
    rad: u8,
    fill: Color32,
    s: Stroke,
) {
    pt.rect(
        r,
        CornerRadius::same(rad),
        fill,
        s,
        egui::StrokeKind::Inside,
    );
}

#[inline]
pub(in crate::app) fn measure_text(
    pt: &egui::Painter,
    t: &str,
    f: FontId,
) -> std::sync::Arc<egui::Galley> {
    pt.layout_no_wrap(t.to_owned(), f, Color32::PLACEHOLDER)
}

#[inline]
pub(in crate::app) fn plain_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    measure_text(painter, text, font).size().x
}

#[inline]
pub(in crate::app) fn galley_mid_y(
    pt: &egui::Painter,
    x: f32,
    y: f32,
    g: std::sync::Arc<egui::Galley>,
    c: Color32,
) {
    pt.galley(egui::pos2(x, y - g.size().y / 2.0), g, c);
}

#[inline]
pub(in crate::app) fn child_in<R>(
    ui: &mut Ui,
    r: egui::Rect,
    l: Layout,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(l));
    add(&mut child)
}

#[inline]
pub(in crate::app) fn temp_flag(ui: &Ui, id: Id) -> bool {
    ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false)
}

#[inline]
pub(in crate::app) fn hover_anim(ui: &Ui, resp: &egui::Response) -> f32 {
    anim(ui, resp.id.with("hover"), resp.hovered())
}

#[inline]
pub(in crate::app) fn hover_fill(
    ui: &Ui,
    r: &egui::Response,
    p: &Palette,
    down: Color32,
) -> (f32, Color32) {
    let h = hover_anim(ui, r);
    let fill = if r.is_pointer_button_down_on() {
        down
    } else {
        p.hover.gamma_multiply(h)
    };
    (h, fill)
}

#[inline]
pub(in crate::app) fn top_down<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::LEFT), add)
        .inner
}

pub(in crate::app) fn wrap_label(
    ui: &mut Ui,
    t: &str,
    f: FontId,
    c: Color32,
    sel: bool,
) -> egui::Response {
    ui.add(
        egui::Label::new(RichText::new(t).font(f).color(c))
            .wrap()
            .selectable(sel),
    )
}

pub(in crate::app) fn code_card<R>(
    ui: &mut Ui,
    p: &Palette,
    margin: Margin,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    card(ui, p.code_bg, p.border, theme::BLOCK_RADIUS, margin, body)
}

#[inline]
pub(in crate::app) fn paint_text(
    pt: &egui::Painter,
    pos: egui::Pos2,
    a: egui::Align2,
    t: &str,
    f: FontId,
    c: Color32,
) -> egui::Rect {
    pt.text(pos, a, t, f, c)
}

#[inline]
pub(in crate::app) fn set_temp<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    id: Id,
    v: T,
) {
    ctx.data_mut(|d| d.insert_temp(id, v));
}

#[inline]
pub(in crate::app) fn hand(resp: egui::Response) -> egui::Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[inline]
pub(in crate::app) fn ax_btn(resp: &egui::Response, label: &str) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
}

#[inline]
pub(in crate::app) fn ax_sel(resp: &egui::Response, selected: bool, label: &str) {
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
}

#[inline]
pub(in crate::app) fn toggle_fill(
    resp: &egui::Response,
    p: &Palette,
    h: f32,
    active: f32,
) -> Color32 {
    if resp.is_pointer_button_down_on() {
        p.border
    } else {
        p.hover
            .gamma_multiply(h * (1.0 - active))
            .lerp_to_gamma(p.highlight, active)
    }
}

/// Linhas roladas para fora de uma lista continuam no mapa de acessibilidade com o retângulo
/// inteiro, por cima do que está à vista (a busca, outras linhas): leitor de tela e automação
/// acertavam o item errado. Aqui o retângulo vira só a parte visível, e a linha escondida sai
/// do mapa. Vai depois do `widget_info`, que escreve o retângulo inteiro.
pub(in crate::app) fn ax_clip(ui: &Ui, resp: &egui::Response) {
    let Some(shown) = ax_visible(resp.rect, ui.clip_rect()) else {
        ui.ctx().accesskit_node_builder(resp.id, |b| b.set_hidden());
        return;
    };
    if shown != resp.rect {
        ui.ctx().accesskit_node_builder(resp.id, |b| {
            b.set_bounds(egui::accesskit::Rect {
                x0: shown.min.x.into(),
                y0: shown.min.y.into(),
                x1: shown.max.x.into(),
                y1: shown.max.y.into(),
            });
        });
    }
}

/// A parte de `r` dentro do recorte, ou None quando nada aparece.
pub(in crate::app) fn ax_visible(r: egui::Rect, clip: egui::Rect) -> Option<egui::Rect> {
    let shown = r.intersect(clip);
    shown.is_positive().then_some(shown)
}

/// Navegação por teclado numa lista de menu: ↑/↓ movem o destaque, Enter escolhe. Cada linha
/// navegável pede o seu número com `row`; a contagem do quadro anterior limita o cursor.
#[derive(Default)]
pub(in crate::app) struct ListNav {
    pub(in crate::app) cursor: Option<usize>,
    /// Linhas contadas no quadro anterior e no atual.
    pub(in crate::app) count: usize,
    pub(in crate::app) next: usize,
    /// Enter neste quadro (vale para a linha do cursor).
    pub(in crate::app) activate: bool,
    /// O cursor andou pelo teclado neste quadro: a linha dele rola para a vista.
    pub(in crate::app) moved: bool,
}

impl ListNav {
    /// Começo do quadro, com as teclas já consumidas.
    pub(in crate::app) fn begin(&mut self, up: bool, down: bool, enter: bool) {
        self.count = self.next;
        self.next = 0;
        if self.count == 0 {
            self.cursor = None;
        } else if let Some(c) = self.cursor
            && c >= self.count
        {
            self.cursor = Some(self.count - 1);
        }
        self.moved = false;
        if down && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| (c + 1).min(self.count - 1)));
            self.moved = true;
        }
        if up && self.count > 0 {
            self.cursor = Some(self.cursor.map_or(0, |c| c.saturating_sub(1)));
            self.moved = true;
        }
        self.activate = enter && self.cursor.is_some();
    }

    /// Reserva a próxima linha; devolve o número dela e se ela está com o destaque.
    pub(in crate::app) fn row(&mut self) -> (usize, bool) {
        let i = self.next;
        self.next += 1;
        (i, self.cursor == Some(i))
    }

    /// Depois de desenhar a linha `i`: o mouse que se mexe sobre ela leva o cursor junto, e a
    /// linha do cursor rola para a vista quando ele andou pelo teclado. Devolve se ela foi escolhida.
    pub(in crate::app) fn track(&mut self, ui: &Ui, i: usize, resp: &egui::Response) -> bool {
        ax_clip(ui, resp);
        if resp.hovered() && ui.input(|inp| inp.pointer.delta() != Vec2::ZERO) {
            self.cursor = Some(i);
        }
        let hot = self.cursor == Some(i);
        if hot && self.moved {
            resp.scroll_to_me(None);
        }
        resp.clicked() || (hot && self.activate)
    }
}

/// Campo de busca de menu, sem moldura: a lupa na mesma vertical dos ícones das linhas, botão ✕
/// discreto para limpar quando há texto e uma linha fina embaixo separando a busca da lista.
pub(in crate::app) fn menu_search(
    ui: &mut Ui,
    p: &Palette,
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let has_text = !text.is_empty();
    let resp = ui.add(
        TextEdit::singleline(text)
            .frame(egui::Frame::NONE.inner_margin(Margin {
                left: (MENU_PAD + ICON + 9.0) as i8,
                right: if has_text { 30 } else { 10 },
                top: 10,
                bottom: 10,
            }))
            .desired_width(f32::INFINITY)
            .font(FontId::proportional(theme::FS_UI))
            .hint_text(RichText::new(hint).color(p.text3)),
    );
    paint_icon(
        ui.painter(),
        egui::pos2(
            resp.rect.left() + MENU_PAD + ICON / 2.0,
            resp.rect.center().y,
        ),
        "⌕",
        15.0,
        p.text3.lerp_to_gamma(p.text2, f32::from(resp.has_focus())),
    );
    if has_text {
        let xr = egui::Rect::from_center_size(
            egui::pos2(resp.rect.right() - 16.0, resp.rect.center().y),
            Vec2::splat(20.0),
        );
        let xresp = ui.interact(xr, resp.id.with("clear"), Sense::click());
        let xh = hover_anim(ui, &xresp);
        if xh > 0.0 {
            rect_fill(
                ui.painter(),
                xr,
                theme::RADIUS_FULL,
                p.hover.gamma_multiply(xh),
            );
        }
        paint_icon(
            ui.painter(),
            xr.center(),
            "✕",
            11.0,
            p.text3.lerp_to_gamma(p.ink, xh),
        );
        if hand(xresp).on_hover_text("Limpar busca").clicked() {
            text.clear();
            resp.request_focus();
        }
    }
    resp
}

/// Linha fina de lado a lado do menu, sem respiro (o respiro fica por conta de quem chama).
pub(in crate::app) fn menu_rule(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    let full = egui::Rect::from_x_y_ranges(
        r.left() - theme::MENU_MARGIN as f32..=r.right() + theme::MENU_MARGIN as f32,
        r.y_range(),
    );
    ui.painter().rect_filled(full, CornerRadius::ZERO, p.border);
}

/// Esmaecimento em cima e embaixo de uma lista que rola, só do lado em que ainda há conteúdo.
pub(in crate::app) fn scroll_fades<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
) {
    scroll_fades_h(ui, out, bg, 18.0);
}

/// Como `scroll_fades`, com a altura do degradê: as áreas grandes (a conversa, as Configurações)
/// pedem um mais longo, para o texto sumir aos poucos em vez de cortar.
pub(in crate::app) fn scroll_fades_h<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
    h: f32,
) {
    scroll_fades_axis(ui, out, bg, h, true);
}

/// Retângulo em degradê: `color` de um lado, transparente do outro (`opaque_top` diz qual).
pub(in crate::app) fn paint_fade(
    painter: &egui::Painter,
    r: egui::Rect,
    color: Color32,
    opaque_top: bool,
) {
    paint_fade_quad(painter, r, color, opaque_top, true);
}

/// Esmaecimento nas pontas esquerda e direita de uma faixa horizontal que rola.
pub(in crate::app) fn scroll_fades_x<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
) {
    scroll_fades_axis(ui, out, bg, 18.0, false);
}

fn scroll_fades_axis<R>(
    ui: &Ui,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    bg: Color32,
    span: f32,
    vertical: bool,
) {
    let r = out.inner_rect;
    let off = out.state.clamped_offset();
    let (lead_off, hidden_trail) = if vertical {
        (off.y, out.content_size.y - off.y - r.height())
    } else {
        (off.x, out.content_size.x - off.x - r.width())
    };
    let lead = (lead_off / span).clamp(0.0, 1.0);
    let trail = (hidden_trail / span).clamp(0.0, 1.0);
    let painter = ui.painter_at(r);
    let (lead_rect, trail_rect) = if vertical {
        (
            egui::Rect::from_min_size(r.min, Vec2::new(r.width(), span)),
            egui::Rect::from_min_size(
                egui::pos2(r.left(), r.bottom() - span),
                Vec2::new(r.width(), span),
            ),
        )
    } else {
        (
            egui::Rect::from_min_size(r.min, Vec2::new(span, r.height())),
            egui::Rect::from_min_size(
                egui::pos2(r.right() - span, r.top()),
                Vec2::new(span, r.height()),
            ),
        )
    };
    if lead > 0.0 {
        paint_fade_quad(&painter, lead_rect, bg.gamma_multiply(lead), true, vertical);
    }
    if trail > 0.0 {
        paint_fade_quad(
            &painter,
            trail_rect,
            bg.gamma_multiply(trail),
            false,
            vertical,
        );
    }
}

pub(in crate::app) fn paint_fade_quad(
    painter: &egui::Painter,
    r: egui::Rect,
    color: Color32,
    opaque_start: bool,
    vertical: bool,
) {
    let (a, b) = if opaque_start {
        (color, Color32::TRANSPARENT)
    } else {
        (Color32::TRANSPARENT, color)
    };
    let (rt, lb) = if vertical { (a, b) } else { (b, a) };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), rt);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.colored_vertex(r.left_bottom(), lb);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// Sombra sutil de recesso na borda direita da sidebar (a página principal projeta sombra leve
/// sobre a calha da sidebar) + fio fino de separação. Apenas 1 quad (2 triângulos) na GPU.
pub(in crate::app) fn paint_sidebar_edge_depth(
    painter: &egui::Painter,
    panel_rect: egui::Rect,
    p: &Palette,
    opacity: f32,
) {
    if opacity <= 0.01 || panel_rect.width() <= 1.0 {
        return;
    }
    let shadow_w = 12.0_f32.min(panel_rect.width());
    let shadow_rect = egui::Rect::from_min_max(
        egui::pos2(panel_rect.right() - shadow_w, panel_rect.top()),
        panel_rect.right_bottom(),
    );
    let shade = Color32::from_black_alpha(if p.dark { 0x36 } else { 0x10 }).gamma_multiply(opacity);
    paint_fade_quad(painter, shadow_rect, shade, false, false);
    painter.vline(
        panel_rect.right() - 0.5,
        panel_rect.y_range(),
        Stroke::new(1.0, p.border.gamma_multiply(opacity)),
    );
}

/// Retângulo arredondado com preenchimento em degradê horizontal suave (recortado pelo raio
/// quando necessário ou via malha de vértices). Usado nos seletores de esforço e provedor.
pub(in crate::app) fn paint_horizontal_gradient(
    painter: &egui::Painter,
    r: egui::Rect,
    left: Color32,
    right: Color32,
) {
    if r.width() <= 0.5 || r.height() <= 0.5 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), left);
    mesh.colored_vertex(r.right_top(), right);
    mesh.colored_vertex(r.right_bottom(), right);
    mesh.colored_vertex(r.left_bottom(), left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Cor espectral suave em ciclo `0..1` (azul-ciano → violeta → coral → dourado → menta → azul).
pub(in crate::app) fn spectral_color(t: f32, dark: bool) -> Color32 {
    const DARK_STOPS: [(f32, [f32; 3]); 6] = [
        (0.00, [78.0, 168.0, 255.0]),  // sky / cyan-blue
        (0.22, [158.0, 124.0, 255.0]), // soft indigo-violet
        (0.45, [255.0, 134.0, 104.0]), // warm coral-peach
        (0.66, [245.0, 196.0, 81.0]),  // luminous gold
        (0.84, [72.0, 213.0, 168.0]),  // emerald mint
        (1.00, [78.0, 168.0, 255.0]),
    ];
    const LIGHT_STOPS: [(f32, [f32; 3]); 6] = [
        (0.00, [46.0, 128.0, 232.0]),
        (0.22, [120.0, 86.0, 224.0]),
        (0.45, [226.0, 96.0, 72.0]),
        (0.66, [214.0, 154.0, 36.0]),
        (0.84, [42.0, 174.0, 132.0]),
        (1.00, [46.0, 128.0, 232.0]),
    ];
    let stops = if dark { &DARK_STOPS } else { &LIGHT_STOPS };
    let u = t.rem_euclid(1.0);
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if u >= t0 && u <= t1 {
            let f = ((u - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
            let s = f * f * (3.0 - 2.0 * f);
            let ch = |i: usize| (c0[i] + (c1[i] - c0[i]) * s).round().clamp(0.0, 255.0) as u8;
            return Color32::from_rgb(ch(0), ch(1), ch(2));
        }
    }
    Color32::from_rgb(78, 168, 255)
}

/// Constrói o halo externo difuso e o fio espectral perimetral do composer (2 malhas GPU leves,
/// zero blur em CPU). Retorna `(halo_externo, fio_borda)` para pintar atrás e na frente do cartão.
pub(in crate::app) fn composer_rgb_shapes(
    r: egui::Rect,
    radius: f32,
    phase: f32,
    strength: f32,
    p: &Palette,
) -> (egui::Shape, egui::Shape) {
    if strength <= 0.005 || r.width() <= 4.0 || r.height() <= 4.0 {
        return (egui::Shape::Noop, egui::Shape::Noop);
    }
    let rad = radius.min(r.width() * 0.5).min(r.height() * 0.5);
    let mut ring: Vec<(egui::Pos2, Vec2)> = Vec::with_capacity(64);
    let push_edge = |ring: &mut Vec<(egui::Pos2, Vec2)>, a: egui::Pos2, b: egui::Pos2, n: Vec2| {
        const SUBS: usize = 6;
        for k in 1..SUBS {
            let t = k as f32 / SUBS as f32;
            ring.push((egui::pos2(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t), n));
        }
    };
    let corners = [
        (
            egui::pos2(r.right() - rad, r.top() + rad),
            -std::f32::consts::FRAC_PI_2,
            0.0_f32,
        ),
        (
            egui::pos2(r.right() - rad, r.bottom() - rad),
            0.0_f32,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            egui::pos2(r.left() + rad, r.bottom() - rad),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            egui::pos2(r.left() + rad, r.top() + rad),
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];
    let edge_normals = [
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-1.0, 0.0),
        Vec2::new(0.0, -1.0),
    ];
    const ARC_SEGS: usize = 7;
    for (ci, &(c, a0, a1)) in corners.iter().enumerate() {
        for k in 0..=ARC_SEGS {
            let a = a0 + (a1 - a0) * (k as f32 / ARC_SEGS as f32);
            let n = Vec2::new(a.cos(), a.sin());
            ring.push((c + n * rad, n));
        }
        let next_c = corners[(ci + 1) % 4];
        let a_end = c + Vec2::new(a1.cos(), a1.sin()) * rad;
        let b_start = next_c.0 + Vec2::new(next_c.1.cos(), next_c.1.sin()) * rad;
        if (b_start - a_end).length() > 1.0 {
            push_edge(&mut ring, a_end, b_start, edge_normals[ci]);
        }
    }
    let n_pts = ring.len();
    let mut arc = Vec::with_capacity(n_pts);
    let mut total_len = 0.0_f32;
    arc.push(0.0);
    for i in 1..n_pts {
        total_len += (ring[i].0 - ring[i - 1].0).length();
        arc.push(total_len);
    }
    total_len += (ring[0].0 - ring[n_pts - 1].0).length();
    let inv_len = 1.0 / total_len.max(1.0);

    let bloom_base = if p.dark { 0.34 } else { 0.20 } * strength;
    let rim_base = if p.dark { 0.88 } else { 0.68 } * strength;

    let mut bloom = egui::Mesh::default();
    let mut rim = egui::Mesh::default();
    for i in 0..n_pts {
        let (pos, nrm) = ring[i];
        let u = arc[i] * inv_len;
        let col = spectral_color(u - phase, p.dark);
        // Feixe luminoso direcional que percorre o perímetro no sentido horário com cauda suave.
        let d = (phase - u).rem_euclid(1.0);
        let comet = if d > 0.92 {
            let t = (d - 0.92) / 0.08;
            t * t * (3.0 - 2.0 * t)
        } else if d <= 0.46 {
            (1.0 - d / 0.46).powf(1.75)
        } else {
            0.0
        };
        let energy = 0.12 + 0.88 * comet;
        let a_inner = (bloom_base * energy).clamp(0.0, 0.48);
        let a_mid = (bloom_base * 0.36 * energy).clamp(0.0, 0.24);
        let c_in = Color32::from_rgba_unmultiplied(
            col.r(),
            col.g(),
            col.b(),
            (a_inner * 255.0).round() as u8,
        );
        let c_mid = Color32::from_rgba_unmultiplied(
            col.r(),
            col.g(),
            col.b(),
            (a_mid * 255.0).round() as u8,
        );
        bloom.colored_vertex(pos - nrm * 0.5, c_in);
        bloom.colored_vertex(pos + nrm * 5.0, c_mid);
        bloom.colored_vertex(pos + nrm * 15.0, Color32::TRANSPARENT);

        let a_rim = (rim_base * energy).clamp(0.0, 0.95);
        let c_rim = Color32::from_rgba_unmultiplied(
            col.r(),
            col.g(),
            col.b(),
            (a_rim * 255.0).round() as u8,
        );
        rim.colored_vertex(pos - nrm * 1.25, c_rim);
        rim.colored_vertex(pos + nrm * 0.4, c_rim);
    }
    for i in 0..n_pts {
        let j = (i + 1) % n_pts;
        let bi = (i * 3) as u32;
        let bj = (j * 3) as u32;
        bloom.add_triangle(bi, bj, bi + 1);
        bloom.add_triangle(bj, bj + 1, bi + 1);
        bloom.add_triangle(bi + 1, bj + 1, bi + 2);
        bloom.add_triangle(bj + 1, bj + 2, bi + 2);

        let ri = (i * 2) as u32;
        let rj = (j * 2) as u32;
        rim.add_triangle(ri, rj, ri + 1);
        rim.add_triangle(rj, rj + 1, ri + 1);
    }
    (egui::Shape::mesh(bloom), egui::Shape::mesh(rim))
}

/// Pílula discreta na divisória de um painel ao passar o mouse (indica arraste e duplo clique).
pub(in crate::app) fn paint_splitter_pill(
    ui: &Ui,
    ctx: &egui::Context,
    resize_id: Id,
    p: &Palette,
) {
    let Some(resp) = ctx.read_response(resize_id) else {
        return;
    };
    let h = anim(ui, resize_id.with("pill"), resp.hovered() || resp.dragged());
    if h <= 0.0 {
        return;
    }
    let reduce = motion(ctx, 1.0) <= 0.0;
    let drag = if reduce {
        if resp.dragged() { 1.0 } else { 0.0 }
    } else {
        anim(ui, resize_id.with("drag"), resp.dragged())
    };
    let c = resp.rect.center();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        resize_id.with("pill-layer"),
    ));
    painter.vline(
        c.x,
        resp.rect.y_range(),
        Stroke::new(1.0, p.border_strong.gamma_multiply(h * 0.45 + drag * 0.35)),
    );
    let pill = egui::Rect::from_center_size(c, Vec2::new(3.0 + 0.5 * drag, 26.0 + 10.0 * drag));
    painter.rect_filled(
        pill,
        CornerRadius::same(theme::RADIUS_XXS),
        p.text3
            .lerp_to_gamma(p.ink, (h * 0.5 + drag * 0.4).min(1.0))
            .gamma_multiply(h),
    );
}

/// Multiplica a opacidade de um `Shape` já montado (usado na entrada suave da sessão escolhida).
pub(in crate::app) fn fade_shape(shape: &mut egui::Shape, alpha: f32) {
    match shape {
        egui::Shape::Rect(s) => {
            s.fill = s.fill.gamma_multiply(alpha);
            s.stroke.color = s.stroke.color.gamma_multiply(alpha);
        }
        egui::Shape::LineSegment { stroke, .. } => {
            stroke.color = stroke.color.gamma_multiply(alpha);
        }
        _ => {}
    }
}

/// Anel discreto de uso da janela de contexto no cabeçalho.
pub(in crate::app) fn paint_ctx_ring(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    share: f32,
    color: Color32,
    track: Color32,
) {
    painter.circle_stroke(c, r, Stroke::new(1.5, track));
    let n = ((share.clamp(0.0, 1.0) * 16.0).round() as usize).max(if share > 0.0 { 2 } else { 0 });
    if n < 2 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let pts: Vec<egui::Pos2> = (0..=n)
        .map(|k| {
            let a = start + std::f32::consts::TAU * share.clamp(0.0, 1.0) * (k as f32 / n as f32);
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
}

/// Abas das Configurações: ícone e nome, na ordem da coluna e dos atalhos ⌘1 a ⌘7.
pub(in crate::app) const SETTINGS_TABS: [(SettingsTab, &str, &str); 7] = [
    (SettingsTab::General, "⚌", "Geral"),
    (SettingsTab::Backdrop, "image", "Fundo"),
    (SettingsTab::Providers, "🌐", "Provedores"),
    (SettingsTab::Mcp, "plug", "MCP"),
    (SettingsTab::Projects, "📁", "Projetos"),
    (SettingsTab::Shortcuts, "keyboard", "Atalhos"),
    (SettingsTab::About, "ⓘ", "Sobre"),
];
/// Abaixo desta largura (do conteúdo do diálogo) a coluna das abas fica só com os ícones.
pub(in crate::app) const SETTINGS_WIDE: f32 = 760.0;
pub(in crate::app) const SETTINGS_KEYS: [Key; 7] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
];
/// Folga entre os cartões e a barra de rolagem das Configurações.
pub(in crate::app) const SCROLL_GUTTER: f32 = 12.0;
/// Coluna que o cabeçalho de cada página deixa livre para o × de fechar e a dica Esc.
pub(in crate::app) const HEADER_CLOSE_W: f32 = theme::ICON_BUTTON + 46.0;
/// Coluna das ações de uma linha de projeto: abrir a pasta, o "⋯" e os vãos.
pub(in crate::app) const PROJECT_ACTIONS_W: f32 = theme::ICON_BUTTON * 2.0 + theme::SPACE_XXL;
/// Respiro entre os grupos de uma página das Configurações.
pub(in crate::app) const GROUP_GAP: f32 = 24.0;

/// Formato único dos atalhos: cada símbolo é uma tecla, separada por espaço ("⌘ ⇧ P", "↑ ↓").
pub(in crate::app) fn fmt_keys(keys: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in keys.chars() {
        if "⌘⇧⌥⌃↑↓←→".contains(ch) || ch.is_whitespace() {
            if !word.is_empty() {
                parts.push(std::mem::take(&mut word));
            }
            if !ch.is_whitespace() {
                parts.push(ch.to_string());
            }
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        parts.push(word);
    }
    parts.join(" ")
}

fn paint_key_box(
    painter: &egui::Painter,
    kr: egui::Rect,
    key: std::sync::Arc<egui::Galley>,
    p: &Palette,
) {
    rect_box(
        painter,
        kr,
        theme::RADIUS_XS,
        p.hover,
        Stroke::new(1.0, p.border),
    );
    painter.galley(kr.center() - key.size() / 2.0, key, p.text2);
}

/// Tecla num quadradinho, alinhada à esquerda da caixa e do tamanho do texto.
pub(in crate::app) fn key_cap(painter: &egui::Painter, r: egui::Rect, keys: &str, p: &Palette) {
    let key = tracked(
        painter,
        &fmt_keys(keys),
        FontId::proportional(theme::FS_CAPTION),
        p.text2,
        theme::TRACK_SMALL,
    );
    let w = (key.size().x + 12.0).max(r.height());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(w.min(r.width()), r.height()));
    paint_key_box(painter, kr, key, p);
}

/// Dica de atalho: a tecla num quadradinho de 18 px e o que ela faz, em texto apagado.
pub(in crate::app) fn key_hint(ui: &mut Ui, keys: &str, what: &str, p: &Palette) {
    let font = FontId::proportional(theme::FS_CAPTION);
    let key = tracked(
        ui.painter(),
        &fmt_keys(keys),
        font.clone(),
        p.text2,
        theme::TRACK_SMALL,
    );
    let word = ui.painter().layout_no_wrap(what.to_owned(), font, p.text3);
    let kw = (key.size().x + 10.0).max(18.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(kw + 6.0 + word.size().x, 18.0), Sense::hover());
    let kr = egui::Rect::from_min_size(r.min, Vec2::new(kw, 18.0));
    paint_key_box(ui.painter(), kr, key, p);
    galley_mid_y(ui.painter(), kr.right() + 6.0, r.center().y, word, p.text3);
}

/// Vão entre o texto do status de fim de turno e as ações da resposta, na mesma linha.
pub(in crate::app) const ACTIONS_GAP: f32 = 12.0;
/// Altura da linha das ações da resposta, quando ela não divide a linha com o status.
pub(in crate::app) const REPLY_ACTIONS_H: f32 = 24.0;

/// Quanto das ações da resposta ("Tentar de novo", "Copiar resposta" e a hora) cabe ao lado do
/// status, do mais completo ao mais enxuto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum ActionsFit {
    /// Nem os dois ícones: as ações vão para uma linha própria.
    None,
    /// Só os ícones (o nome fica na dica).
    Icons,
    /// Ícones com rótulo.
    Labeled,
    /// Rótulos e a hora da resposta.
    Timed,
}

impl ActionsFit {
    /// Larguras medidas na tela, com folga: dois ícones de 24; os dois rótulos em `FS_SMALL`
    /// (236); mais a hora em `FS_CAPTION` ("Respondida ontem às 14:32", 150).
    pub(in crate::app) fn of(room: f32) -> Self {
        match room {
            r if r >= 400.0 => ActionsFit::Timed,
            r if r >= 250.0 => ActionsFit::Labeled,
            r if r >= 52.0 => ActionsFit::Icons,
            _ => ActionsFit::None,
        }
    }
}

/// Link com ícone do rodapé dos menus: clareia ao passar o mouse.
pub(in crate::app) fn icon_link(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    p: &Palette,
) -> egui::Response {
    icon_action(ui, glyph, text, true, p)
}

/// Botão da barra de um bloco (código, saída, diff): só o ícone, com o nome na dica. Assim
/// "Copiar" e "Terminal" não se repetem por extenso em cada bloco da resposta.
pub(in crate::app) fn bar_icon(ui: &mut Ui, glyph: &str, tip: &str, p: &Palette) -> egui::Response {
    hand(icon_action(ui, glyph, tip, false, p)).on_hover_text(tip)
}

/// O miolo de `icon_link` e `bar_icon`: ícone e, se `labeled`, o texto ao lado. O texto é
/// sempre o nome que o leitor de tela diz.
pub(in crate::app) fn icon_action(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    labeled: bool,
    p: &Palette,
) -> egui::Response {
    let galley =
        labeled.then(|| measure_text(ui.painter(), text, FontId::proportional(theme::FS_SMALL)));
    let width = galley
        .as_ref()
        .map_or(26.0, |g| ICON + 6.0 + g.size().x + 12.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
    ax_btn(&resp, text);
    let h = hover_anim(ui, &resp);
    rect_fill(
        ui.painter(),
        pressed(ui, &resp, r),
        theme::RADIUS_S,
        p.hover.gamma_multiply(h),
    );
    let c = p.text3.lerp_to_gamma(p.ink, h);
    let at = if labeled {
        egui::pos2(r.left() + 6.0 + ICON / 2.0 - 1.0, r.center().y)
    } else {
        r.center()
    };
    paint_check_or_icon(ui, &resp, at, glyph, Some(13.0), c, p.success);
    if let Some(galley) = galley {
        galley_mid_y(
            ui.painter(),
            r.left() + 6.0 + ICON + 4.0,
            r.center().y,
            galley,
            c,
        );
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// O branch do git no começo de `room` (o ícone e o nome, cortado se precisar); some quando não
/// cabe nem um pedaço legível.
pub(in crate::app) fn branch_tag(ui: &mut Ui, p: &Palette, room: egui::Rect, name: &str) {
    if room.width() < 74.0 {
        return;
    }
    ui.painter().vline(
        room.left() + 2.0,
        (room.center().y - 7.0)..=(room.center().y + 7.0),
        Stroke::new(1.0, p.border),
    );
    // Cortado no fim: o começo do nome ("feat/…", "fix/…") é o que se reconhece de relance, e o
    // nome inteiro está na dica.
    let at = egui::pos2(room.left() + 12.0, room.center().y);
    paint_icon(
        ui.painter(),
        egui::pos2(at.x + 6.0, at.y),
        "repo",
        13.0,
        p.text3,
    );
    let max_w = (room.right() - (at.x + 17.0) - 10.0).max(24.0);
    let r = paint_elided(
        ui.painter(),
        egui::pos2(at.x + 17.0, at.y),
        name,
        FontId::monospace(theme::MONO_SMALL),
        p.text3,
        max_w,
    );
    let resp = ui.interact(
        egui::Rect::from_min_max(egui::pos2(at.x, r.top()), r.max),
        Id::unique("branch-do-projeto"),
        Sense::hover(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Branch do git: {name}"))
    });
    resp.on_hover_text(format!("Branch do git nesta pasta: {name}"));
}

/// (diferente de `InputState::consume_key`, que usa `matches_logically` e ignora Shift/Alt extras).
pub(in crate::app) fn consume_exact_key(ui: &Ui, mods: egui::Modifiers, key: Key) -> bool {
    ui.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|e| {
            if !hit && matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && modifiers.matches_exact(mods)) {
                hit = true;
                return false;
            }
            true
        });
        hit
    })
}

pub(crate) fn composer_id() -> Id {
    ids::composer()
}

/// Do fim do ícone "+" até o texto: alinha a borda esquerda de "+" (`10 + 8 = 18 px`) com o texto e anexos.
pub(in crate::app) const TEXT_INSET: f32 = 8.0;
/// O campo cresce com o texto até umas 8 linhas; depois rola.
pub(in crate::app) const COMPOSER_MAX_H: f32 = 160.0;
/// Altura máxima da lista de modelos.
pub(in crate::app) const MODEL_LIST_H: f32 = 320.0;

/// Botão de ícone da barra do campo de mensagem, na altura dos chips.
pub(in crate::app) fn control_button(
    ui: &mut Ui,
    glyph: &str,
    tip: &str,
    enabled: bool,
    p: &Palette,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_H), Sense::click());
    ax_btn(&resp, tip);
    let resp = if enabled {
        hand(resp)
    } else if resp.hovered() {
        resp.on_hover_cursor(egui::CursorIcon::NotAllowed)
    } else {
        resp
    };
    let (h, bg) = if enabled {
        hover_fill(ui, &resp, p, p.border)
    } else {
        (0.0, Color32::TRANSPARENT)
    };
    if bg.a() > 0 {
        rect_fill(ui.painter(), r, theme::BUTTON_RADIUS, bg);
    }
    let icon_c = if enabled {
        p.text3.lerp_to_gamma(p.ink, h)
    } else {
        p.text3.gamma_multiply(0.55)
    };
    // Mesmo tamanho dos outros ícones da barra; o traço fino do Lucide já basta.
    paint_icon(ui.painter(), r.center(), glyph, 16.0, icon_c);
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Linha de menu que participa da navegação por teclado. Devolve se foi escolhida (clique ou
/// Enter com o destaque nela) e a resposta, para dicas.
pub(in crate::app) fn nav_row(
    ui: &mut Ui,
    p: &Palette,
    nav: &mut ListNav,
    row: MenuRow,
) -> (bool, egui::Response) {
    let (i, hot) = nav.row();
    let resp = MenuRow {
        hot: Some(hot),
        ..row
    }
    .show(ui, p);
    (nav.track(ui, i, &resp), resp)
}

/// Rodapé dos menus do campo: uma faixa de 30 px com o recuo das linhas.
pub(in crate::app) fn menu_footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.add_space(MENU_PAD - 2.0);
        add(ui);
    });
}

/// Moldura padrão de cartão com preenchimento, borda de 1 px, raio e margem interna.
pub(in crate::app) fn card<R>(
    ui: &mut Ui,
    fill: Color32,
    border: Color32,
    radius: u8,
    margin: Margin,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
}

/// Tecla de atalho num quadradinho.
pub(in crate::app) fn kbd(ui: &mut Ui, key: &str, p: &Palette) {
    egui::Frame::new()
        .fill(p.highlight)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_S))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(key).size(theme::FS_SMALL).color(p.text2));
        });
}

/// Assinatura O(1) para caches de altura/culling: comprimento + pontas da mensagem.
pub(in crate::app) fn fast_msg_sig(s: &str) -> u64 {
    let b = s.as_bytes();
    let mut h = crate::util::Fnv64::seeded((b.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    h.bytes(&b[..b.len().min(64)]);
    h.bytes(&b[b.len().saturating_sub(64)..]);
    h.finish_u64()
}

pub(in crate::app) fn palette_key(p: &Palette) -> u64 {
    let mut h = crate::util::Fnv64::seeded(u64::from(p.dark));
    for c in [
        p.ink,
        p.text2,
        p.text3,
        p.accent,
        p.highlight,
        p.page,
        p.code_bg,
        p.border,
    ] {
        h.bytes(&c.to_array());
    }
    h.finish_u64()
}

#[derive(Clone, Default)]
pub(in crate::app) struct WrapRows {
    pub(in crate::app) key: (usize, u64, i32),
    pub(in crate::app) offsets: Vec<f32>,
}

impl WrapRows {
    pub(in crate::app) fn prepare(
        &mut self,
        n: usize,
        sig: u64,
        text_w: f32,
        digit: f32,
        line_chars: impl Fn(usize) -> usize,
    ) {
        let key = (n, sig, (text_w * 2.0) as i32);
        if self.key == key && self.offsets.len() == n + 1 {
            return;
        }
        self.key = key;
        self.offsets.clear();
        self.offsets.reserve(n + 1);
        let cols = (text_w / digit.max(1.0)).floor().max(1.0) as usize;
        let mut acc = 0.0f32;
        for i in 0..n {
            self.offsets.push(acc);
            let wraps = line_chars(i).max(1).div_ceil(cols);
            acc += (wraps as f32 * CODE_ROW_H).max(CODE_ROW_H);
        }
        self.offsets.push(acc);
    }

    pub(in crate::app) fn range(&self, n: usize, vp: egui::Rect) -> std::ops::Range<usize> {
        let start = self.offsets[1..]
            .partition_point(|&bottom| bottom < vp.min.y)
            .min(n);
        let end = self.offsets[..n]
            .partition_point(|&top| top <= vp.max.y)
            .min(n);
        start..end.max(start)
    }

    pub(in crate::app) fn apply_fixes(&mut self, fixes: &[(usize, f32)]) {
        if fixes.is_empty() {
            return;
        }
        let n = self.offsets.len().saturating_sub(1);
        let mut shift = 0.0f32;
        let mut fi = 0;
        let mut prev_old = self.offsets[0];
        for idx in 0..n {
            let cur_old = self.offsets[idx + 1];
            let old_h = cur_old - prev_old;
            prev_old = cur_old;
            if fi < fixes.len() && fixes[fi].0 == idx {
                shift += fixes[fi].1 - old_h;
                fi += 1;
            }
            self.offsets[idx + 1] += shift;
        }
    }
}
/// Linha de botões de um diálogo, alinhada à direita (o primeiro que entra fica na ponta).
pub(in crate::app) fn button_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            add(ui);
        },
    );
}

/// Anel de foco do teclado (Tab), para quem navega sem mouse.
pub(in crate::app) fn focus_ring(
    ui: &Ui,
    resp: &egui::Response,
    r: egui::Rect,
    radius: u8,
    p: &Palette,
) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r.expand(2.0),
            CornerRadius::same(radius + 2),
            Stroke::new(1.5, p.accent),
            egui::StrokeKind::Outside,
        );
    }
}

type TabularWidthKey = (u32, u32, egui::FontFamily);

fn tabular_digit_widths(painter: &egui::Painter, font: &FontId) -> ([f32; 10], f32) {
    std::thread_local! {
        static CACHE: std::cell::RefCell<HashMap<TabularWidthKey, ([f32; 10], f32)>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let key: TabularWidthKey = (
        font.size.to_bits(),
        painter.ctx().pixels_per_point().to_bits(),
        font.family.clone(),
    );
    CACHE.with(|cache| {
        if let Some(hit) = cache.borrow().get(&key).copied() {
            return hit;
        }
        let widths: [f32; 10] = std::array::from_fn(|d| {
            painter
                .layout_no_wrap(d.to_string(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        });
        let cell = widths.iter().copied().fold(0.0, f32::max);
        let mut map = cache.borrow_mut();
        if map.len() >= 32 {
            map.clear();
        }
        map.insert(key, (widths, cell));
        (widths, cell)
    })
}

/// Texto com algarismos tabulares na fonte do texto: cada dígito fica centrado numa célula da
/// largura do mais largo, e contadores que mudam ao vivo não fazem o resto da linha andar. O
/// `LayoutJob` serve tanto para pintar quanto para um `Label` que corta. Devolve também a folga
/// depois do último dígito, que o `LayoutJob` não guarda (não há espaço no fim de um trecho).
pub(crate) fn tabular_job(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    color: Color32,
) -> (egui::text::LayoutJob, f32) {
    let fmt = egui::TextFormat::simple(font.clone(), color);
    if !text.bytes().any(|b| b.is_ascii_digit()) {
        return (
            egui::text::LayoutJob::single_section(text.to_owned(), fmt),
            0.0,
        );
    }
    let (widths, cell) = tabular_digit_widths(painter, font);
    let mut job = egui::text::LayoutJob::default();
    let mut slack = 0.0;
    for (run, digit) in tabular_runs(text) {
        if !digit {
            job.append(run, slack, fmt.clone());
            slack = 0.0;
            continue;
        }
        for (k, d) in run.bytes().enumerate() {
            let half = (cell - widths[(d - b'0') as usize]) / 2.0;
            job.append(&run[k..k + 1], slack + half, fmt.clone());
            slack = half;
        }
    }
    (job, slack)
}

/// Largura que `paint_tabular` vai ocupar.
pub(in crate::app) fn tabular_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, Color32::PLACEHOLDER);
    painter.layout_job(job).size().x + slack
}

/// Trechos seguidos de algarismos e de não algarismos.
pub(in crate::app) fn tabular_runs(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let digit = first.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digit)
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        rest = tail;
        Some((run, digit))
    })
}

/// Texto numa linha com algarismos tabulares; devolve a largura ocupada.
pub(in crate::app) fn paint_tabular(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    font: &FontId,
    color: Color32,
) -> f32 {
    let (job, slack) = tabular_job(painter, text, font, color);
    let g = painter.layout_job(job);
    let w = g.size().x + slack;
    painter.galley(
        egui::pos2(left_center.x, left_center.y - g.size().y / 2.0),
        g,
        color,
    );
    w
}

pub(in crate::app) fn text_link(ui: &mut Ui, text: &str, size: f32, p: &Palette) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::proportional(size),
        Color32::PLACEHOLDER,
    );
    let (r, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    ax_btn(&resp, text);
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    ui.painter()
        .galley(r.min, galley, p.text3.lerp_to_gamma(p.ink, h));
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp
}

/// `left_center` é o meio da borda esquerda; devolve o retângulo ocupado.
pub(in crate::app) fn paint_elided(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> egui::Rect {
    // A cor vai na hora de pintar: o mesmo texto com outra cor (passar o mouse, tema) reaproveita
    // a galley guardada em vez de montar outra a cada quadro.
    paint_line(
        painter,
        left_center,
        egui::text::LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER),
        color,
        max_w,
    )
    .0
}

/// Pinta `job` numa linha só, cortada em `max_w`. Devolve onde ficou e se foi cortada.
pub(in crate::app) fn paint_line(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    mut job: egui::text::LayoutJob,
    color: Color32,
    max_w: f32,
) -> (egui::Rect, bool) {
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    let galley = painter.layout_job(job);
    let rect = egui::Rect::from_min_size(
        left_center - Vec2::new(0.0, galley.size().y / 2.0),
        galley.size(),
    );
    let cut = galley.elided;
    painter.galley(rect.min, galley, color);
    (rect, cut)
}

/// A conversa em Markdown, para colar em outro lugar: título, mensagens da pessoa e do agente
/// Só procura quando a versão minúscula tem o mesmo tamanho; senão as posições não batem.
pub(in crate::app) fn match_range(text: &str, q: &str) -> Option<std::ops::Range<usize>> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let start = lower.find(&q)?;
    let end = start + q.len();
    (text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(start..end)
}

/// Principal (ou de apagar) desligado: a forma cheia do principal, só apagada e sem contorno
/// (com borda ele virava um botão secundário comum). Fundo, contorno e texto.
pub(in crate::app) fn disabled_solid(p: &Palette) -> (Color32, Color32, Color32) {
    (
        p.ink.gamma_multiply(if p.dark { 0.08 } else { 0.07 }),
        Color32::TRANSPARENT,
        if p.dark {
            p.text2.gamma_multiply(0.86)
        } else {
            p.text3
        },
    )
}

/// Fundo do trecho que bate com a busca: um cinza da própria tinta, sem cor de destaque.
pub(in crate::app) fn search_mark(p: &Palette) -> Color32 {
    p.ink.gamma_multiply(if p.dark { 0.18 } else { 0.11 })
}

/// Como `paint_elided`, com o trecho buscado (`q`) com fundo marcado. Diz se o texto foi cortado.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn paint_match(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    q: &str,
    font: FontId,
    color: Color32,
    mark: Color32,
    max_w: f32,
) -> bool {
    let plain = egui::TextFormat {
        font_id: font,
        color: Color32::PLACEHOLDER,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    match match_range(text, q) {
        Some(m) => {
            job.append(&text[..m.start], 0.0, plain.clone());
            job.append(
                &text[m.clone()],
                0.0,
                egui::TextFormat {
                    background: mark,
                    ..plain.clone()
                },
            );
            job.append(&text[m.end..], 0.0, plain);
        }
        None => job.append(text, 0.0, plain),
    }
    paint_line(painter, left_center, job, color, max_w).1
}

/// Linha de informação no alto de um menu (de quem é, quanto gastou): cinza, sem clique.
pub(in crate::app) fn menu_caption(ui: &mut Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MENU_PAD);
        ui.add(
            egui::Label::new(RichText::new(text).size(theme::FS_SMALL).color(p.text3)).truncate(),
        );
    });
    ui.add_space(theme::SPACE_XXS);
}

/// Item de menu com ícone à esquerda e atalho (ou nada) à direita.
pub(in crate::app) fn menu_item(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
    keys: &str,
) -> egui::Response {
    let keys = fmt_keys(keys);
    MenuRow {
        lead: Some((glyph, p.text2)),
        title: label,
        trailing: &keys,
        ..MenuRow::default()
    }
    .show(ui, p)
}

/// Item de menu que apaga algo: ícone e texto em vermelho.
pub(in crate::app) fn menu_danger(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
) -> egui::Response {
    MenuRow {
        lead: Some((glyph, p.danger)),
        title: label,
        danger: true,
        ..MenuRow::default()
    }
    .show(ui, p)
}

/// Por quanto tempo (s) um botão de copiar mostra o ✓ depois do clique, e quanto leva para o ✓
/// se desenhar.
pub(in crate::app) const COPIED_S: f64 = 1.5;
pub(in crate::app) const CHECK_DRAW_S: f32 = 0.25;

/// Progresso (0→1) do ✓ que um botão de copiar (ícone ⧉) mostra por um instante depois do clique.
pub(in crate::app) fn copy_check(ui: &Ui, resp: &egui::Response, glyph: &str) -> Option<f32> {
    if glyph != "⧉" {
        return None;
    }
    let id = resp.id.with("copiado");
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        set_temp(ui.ctx(), id, now);
    }
    let age = now - ui.data(|d| d.get_temp::<f64>(id))?;
    if age >= COPIED_S {
        return None;
    }
    let draw = motion(ui.ctx(), CHECK_DRAW_S) as f64;
    if age < draw {
        ui.ctx().request_repaint();
    } else {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(COPIED_S - age));
    }
    Some(if age < draw {
        egui::emath::easing::cubic_out((age / draw) as f32)
    } else {
        1.0
    })
}

/// ✓ que se desenha até `t` (0→1): a perna curta primeiro, depois a longa.
pub(in crate::app) fn paint_check(
    painter: &egui::Painter,
    c: egui::Pos2,
    size: f32,
    t: f32,
    color: Color32,
) {
    let [a, b, d] = [
        Vec2::new(-0.34, 0.02),
        Vec2::new(-0.1, 0.26),
        Vec2::new(0.36, -0.24),
    ]
    .map(|v| c + v * size);
    let short = (t / 0.35).min(1.0);
    let mut pts = vec![a, a.lerp(b, short)];
    if t > 0.35 {
        pts.push(b.lerp(d, (t - 0.35) / 0.65));
    }
    painter.add(egui::Shape::line(
        pts,
        Stroke::new((size * 0.12).max(1.5), color),
    ));
}

/// Fundo de um botão sob o clique: encolhe 2% (o conteúdo fica no lugar).
pub(in crate::app) fn pressed(ui: &Ui, resp: &egui::Response, r: egui::Rect) -> egui::Rect {
    if motion(ui.ctx(), 1.0) <= 0.0 {
        return r;
    }
    let t = anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on());
    r.shrink2(r.size() * 0.01 * t)
}
/// `elide_middle` na largura dada, medindo o texto de verdade (busca binária no número de letras).
pub(in crate::app) fn fit_middle(
    painter: &egui::Painter,
    s: &str,
    font: &FontId,
    max_w: f32,
) -> String {
    let fits = |t: &str| {
        painter
            .layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
            <= max_w
    };
    if fits(s) {
        return s.to_string();
    }
    let (mut lo, mut hi) = (5, s.chars().count());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&elide_middle(s, mid)) {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    elide_middle(s, lo)
}
