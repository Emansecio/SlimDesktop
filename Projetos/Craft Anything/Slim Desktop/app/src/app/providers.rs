//! Aba "Provedores" das Configurações: o login do Slim com logo, estado e ações por provedor.

use super::*;
use crate::accounts::{self, Accounts, Meta, Method, PROVIDERS, PULSE, Stage};
use slim_tui::api::LoginProvider;

/// Logos dos provedores (máscaras de 96 px; a cor vem do tema). Ver CREDITS.md.
const LOGO_FILES: [(&str, &[u8]); 7] = [
    (
        "anthropic",
        include_bytes!("../../assets/logos/anthropic.png"),
    ),
    ("openai", include_bytes!("../../assets/logos/openai.png")),
    ("xai", include_bytes!("../../assets/logos/xai.png")),
    (
        "opencode",
        include_bytes!("../../assets/logos/opencode.png"),
    ),
    ("cline", include_bytes!("../../assets/logos/cline.png")),
    (
        "commandcode",
        include_bytes!("../../assets/logos/commandcode.png"),
    ),
    ("devin", include_bytes!("../../assets/logos/devin.png")),
];

/// Lado do quadro do logo, do logo dentro dele e o recuo dos painéis sob a linha.
pub(super) const SETTINGS_TILE: f32 = 36.0;
const LOGO: f32 = 20.0;
const PANEL_INDENT: f32 = SETTINGS_TILE + 12.0;
/// Quanto tempo o botão "Confirmar" fica no lugar de "Desconectar".
pub(super) const CONFIRM_FOR: Duration = Duration::from_secs(4);
const MODEL_ROW: f32 = 28.0;
/// Quantos modelos a caixa mostra antes do link "Mostrar os N modelos".
const MODELS_SHOWN: usize = 6;
/// Quanto tempo (s) "Conferir logins" mostra "Conferido".
const CHECKED_FOR: f64 = 1.5;

/// Lê um logo como máscara: só a transparência importa, a cor é aplicada ao desenhar.
fn decode_mask(bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    if !img.color().has_alpha() {
        return None;
    }
    let rgba = img.into_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let mask: Vec<u8> = rgba
        .pixels()
        .flat_map(|px| [255, 255, 255, px[3]])
        .collect();
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &mask))
}

/// Logo carregado e o recorte quadrado (em coordenadas de textura) em volta da parte pintada:
/// cada arquivo tem margens próprias, e o recorte faz todos ocuparem a mesma caixa na tela.
#[derive(Clone)]
pub(crate) struct Logo {
    pub tex: egui::TextureHandle,
    pub uv: egui::Rect,
}

/// Quadrado em volta dos pontos com tinta (alfa > 24), centrado neles e com 4% de folga.
/// Sem tinta nenhuma, a imagem inteira.
fn ink_square(image: &egui::ColorImage) -> egui::Rect {
    let [w, h] = image.size;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, c) in image.pixels.iter().enumerate() {
        if c.a() > 24 {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let side = (x1 - x0).max(y1 - y0) as f32 * 1.04;
    let c = egui::pos2((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0);
    let r = egui::Rect::from_center_size(c, Vec2::splat(side));
    egui::Rect::from_min_max(
        egui::pos2(r.min.x / w as f32, r.min.y / h as f32),
        egui::pos2(r.max.x / w as f32, r.max.y / h as f32),
    )
}

/// O que a pessoa pediu neste quadro; aplicado depois de desenhar.
enum Act {
    Recheck,
    Connect(LoginProvider),
    Cancel,
    SaveKey,
    SubmitCode(String),
    AskDisconnect(LoginProvider),
    Disconnect(LoginProvider),
    Use(LoginProvider),
    Refresh(LoginProvider),
    SetAnthropicFast(bool),
    Open(String),
    Copy(String, &'static str),
}

struct RowCx<'a> {
    p: Palette,
    acc: &'a Accounts,
    logos: &'a HashMap<&'static str, Logo>,
    anthropic_fast: bool,
    /// Texto do formulário de chave aberto (editado aqui, devolvido ao fim do quadro).
    key: &'a mut Option<(LoginProvider, String)>,
    focus_key: &'a mut bool,
    ask: Option<(LoginProvider, Instant)>,
    acts: Vec<Act>,
}

/// Só endereços da web saem para o navegador.
#[cfg(test)]
use crate::util::is_web_url;
use crate::util::open_url;

/// Marca padrão dos provedores sem logo: uma centelha de quatro pontas.
fn spark_parts(r: egui::Rect) -> [Vec<egui::Pos2>; 5] {
    let c = r.center();
    let outer = r.width().min(r.height()) / 2.0;
    let inner = outer * 0.26;
    let tip = |k: usize| {
        c + egui::emath::Rot2::from_angle(k as f32 * std::f32::consts::FRAC_PI_2)
            * Vec2::new(0.0, -outer)
    };
    let waist = |k: usize| {
        c + egui::emath::Rot2::from_angle((k as f32 + 0.5) * std::f32::consts::FRAC_PI_2)
            * Vec2::new(0.0, -inner * std::f32::consts::SQRT_2)
    };
    let arm = |k: usize| vec![waist((k + 3) % 4), tip(k), waist(k)];
    [
        arm(0),
        arm(1),
        arm(2),
        arm(3),
        vec![waist(0), waist(1), waist(2), waist(3)],
    ]
}

pub(super) fn paint_provider_logo(
    painter: &egui::Painter,
    r: egui::Rect,
    m: &Meta,
    logos: &HashMap<&'static str, Logo>,
    color: Color32,
) {
    match m.logo.and_then(|name| logos.get(name)) {
        Some(logo) => {
            painter.image(logo.tex.id(), r, logo.uv, color);
        }
        None => {
            for part in spark_parts(r.shrink(1.0)) {
                painter.add(egui::Shape::convex_polygon(part, color, Stroke::NONE));
            }
        }
    }
}

/// Quadro arredondado das linhas de Configurações com pulso de destaque ao conectar/atualizar.
pub(super) fn settings_tile(
    ui: &Ui,
    r: egui::Rect,
    p: &Palette,
    pulse: f32,
    paint_inner: impl FnOnce(&egui::Painter),
) {
    ui.painter().rect(
        r,
        CornerRadius::same(theme::BUTTON_RADIUS),
        p.raised,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    paint_inner(ui.painter());
    if pulse > 0.0 {
        ui.painter().rect_stroke(
            r.expand(2.0 + 3.0 * (1.0 - pulse)),
            CornerRadius::same(theme::BUTTON_RADIUS + 3),
            Stroke::new(1.5, p.success.gamma_multiply(pulse)),
            egui::StrokeKind::Outside,
        );
    }
}

/// Quadro arredondado com o logo; `pulse` (1→0) é o destaque de quem acabou de conectar.
fn provider_tile(ui: &Ui, r: egui::Rect, m: &Meta, cx: &RowCx, pulse: f32) {
    let p = &cx.p;
    settings_tile(ui, r, p, pulse, |painter| {
        paint_provider_logo(
            painter,
            egui::Rect::from_center_size(r.center(), Vec2::splat(LOGO)),
            m,
            cx.logos,
            p.ink,
        );
    });
}

/// Etiqueta pequena ("Em uso", "padrão"); `t` é a opacidade.
pub(super) fn pill(ui: &mut Ui, text: &str, color: Color32, t: f32) {
    let w = tag_width(ui.painter(), text);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, TAG_H), Sense::hover());
    paint_tag(
        ui.painter(),
        r.left_center(),
        text,
        color.gamma_multiply(t),
        color.gamma_multiply(0.14 * t),
    );
}

/// Recuo dos modelos sob o provedor: o nome do modelo começa na vertical do nome do provedor.
const NEST: f32 = ICON + 9.0;

/// Fundo de uma linha de menu desenhada à mão, com o destaque do teclado (`hot`).
fn row_fill(ui: &Ui, p: &Palette, r: egui::Rect, resp: &egui::Response, hot: bool) -> f32 {
    let lit = anim(ui, resp.id.with("hover"), hot);
    let fill = if resp.is_pointer_button_down_on() {
        p.border
    } else {
        p.hover.gamma_multiply(lit)
    };
    rect_fill(ui.painter(), r, theme::ROW_RADIUS, fill);
    lit
}

/// Logo do provedor na vertical dos ícones das linhas de menu.
fn row_logo(
    ui: &Ui,
    r: egui::Rect,
    left: f32,
    size: f32,
    m: &Meta,
    logos: &HashMap<&'static str, Logo>,
    color: Color32,
) {
    let c = egui::pos2(left + MENU_PAD + ICON / 2.0, r.center().y);
    paint_provider_logo(
        ui.painter(),
        egui::Rect::from_center_size(c, Vec2::splat(size)),
        m,
        logos,
        color,
    );
}

/// Nome curto do provedor para as abas horizontais do seletor de modelos.
fn short_provider_name(m: &Meta) -> &'static str {
    match m.store_key {
        "anthropic" => "Claude",
        "openai-codex" => "Codex",
        "opencode-zen" => "Zen",
        "opencode-go" => "Go",
        "command-code" => "Command",
        "clinepass" => "Cline",
        "open-design" => "Open Design",
        _ => m.name,
    }
}

/// Linha compacta de cabeçalho do provedor selecionado (sem acordeão): nome, estado e botão de recarregar.
#[allow(clippy::too_many_arguments)]
fn active_provider_bar(
    ui: &mut Ui,
    p: &Palette,
    m: &Meta,
    logos: &HashMap<&'static str, Logo>,
    active: bool,
    loading: bool,
    can_refresh: bool,
) -> bool {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    let logo = egui::pos2(r.left() + MENU_PAD + 7.0, r.center().y);
    paint_provider_logo(
        ui.painter(),
        egui::Rect::from_center_size(logo, Vec2::splat(13.0)),
        m,
        logos,
        p.text2,
    );
    let x = r.left() + MENU_PAD + 19.0;
    let right_reserved = if loading || can_refresh {
        28.0
    } else {
        MENU_PAD
    };
    let name_r = paint_elided(
        ui.painter(),
        egui::pos2(x, r.center().y),
        m.name,
        theme::medium(theme::FS_CAPTION),
        p.text2,
        (r.right() - right_reserved - x - 68.0).max(40.0),
    );
    if active {
        paint_tag(
            ui.painter(),
            egui::pos2(name_r.right() + 7.0, r.center().y),
            "em uso",
            p.text3,
            p.hover.gamma_multiply(1.6),
        );
    } else {
        let note_x = name_r.right() + 7.0;
        let note_w = (r.right() - right_reserved - note_x - 4.0).max(0.0);
        if note_w > 40.0 {
            paint_elided(
                ui.painter(),
                egui::pos2(note_x, r.center().y),
                "· troca o provedor do Slim",
                FontId::proportional(theme::FS_CAPTION),
                p.text3,
                note_w,
            );
        }
    }
    refresh_control(
        ui,
        p,
        egui::pos2(r.right() - MENU_PAD - 6.0, r.center().y),
        m,
        loading,
        can_refresh,
    )
}

/// Recarregar os modelos de um provedor, centrado em `c`: o botão ou, enquanto carrega, o
/// indicador. Devolve se a pessoa pediu para recarregar.
fn refresh_control(
    ui: &mut Ui,
    p: &Palette,
    c: egui::Pos2,
    m: &Meta,
    loading: bool,
    can_refresh: bool,
) -> bool {
    if loading {
        spinner(ui, c, 4.0, p.text2);
        return false;
    }
    if !can_refresh {
        return false;
    }
    let rr = egui::Rect::from_center_size(c, Vec2::splat(20.0));
    let resp = ui.interact(
        rr,
        Id::unique(("refresh-prov", m.store_key)),
        Sense::click(),
    );
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    if h > 0.0 {
        ui.painter().rect_filled(
            rr,
            CornerRadius::same(theme::RADIUS_S),
            p.hover.gamma_multiply(h),
        );
    }
    paint_icon(
        ui.painter(),
        rr.center(),
        "↻",
        12.0,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("Recarregar modelos de {}", m.name))
        .clicked()
}

/// O padrão do provedor, quando está na lista: aí a linha do próprio modelo leva a etiqueta
/// "padrão" e dispensa a linha "Modelo padrão".
fn listed_default<'a>(default: Option<&'a str>, models: &[accounts::Model]) -> Option<&'a str> {
    default.filter(|d| models.iter().any(|m| m.id == *d))
}

/// Rótulo do grupo na busca: o provedor de onde vêm os modelos que casaram.
fn group_label(ui: &mut Ui, p: &Palette, m: &Meta, logos: &HashMap<&'static str, Logo>) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    row_logo(ui, r, r.left(), 12.0, m, logos, p.text3);
    paint_elided(
        ui.painter(),
        egui::pos2(r.left() + MENU_PAD + NEST, r.center().y),
        m.name,
        theme::medium(theme::FS_SMALL),
        p.text3,
        r.width() - 40.0,
    );
}

/// "Conectar outro provedor" com quantos são, prévia opcional e a seta do grupo recolhido.
fn more_header(
    ui: &mut Ui,
    p: &Palette,
    n: usize,
    preview: &str,
    open: bool,
    hot: bool,
) -> egui::Response {
    let (r, row) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), theme::ROW_H),
        Sense::click(),
    );
    ax_sel(&row, open, "Conectar outro provedor");
    let lit = row_fill(ui, p, r, &row, hot);
    paint_icon(
        ui.painter(),
        egui::pos2(r.left() + MENU_PAD + ICON / 2.0, r.center().y),
        "plug",
        ICON,
        p.text3.lerp_to_gamma(p.text2, lit),
    );
    let x = r.left() + MENU_PAD + NEST;
    let label = paint_elided(
        ui.painter(),
        egui::pos2(x, r.center().y),
        "Conectar outro provedor",
        FontId::proportional(theme::FS_UI),
        p.text2.lerp_to_gamma(p.ink, lit),
        r.width() - 120.0,
    );
    let tag = paint_tag(
        ui.painter(),
        egui::pos2(label.right() + 8.0, r.center().y),
        &n.to_string(),
        p.text3,
        p.hover.gamma_multiply(1.8),
    );
    if !open && !preview.is_empty() {
        let px = tag.right() + 10.0;
        let max_w = r.right() - MENU_PAD - 18.0 - px;
        if max_w > 40.0 {
            paint_elided(
                ui.painter(),
                egui::pos2(px, r.center().y),
                preview,
                FontId::proportional(theme::FS_SMALL),
                p.text3,
                max_w,
            );
        }
    }
    let t = anim(ui, row.id.with("open"), open);
    paint_chevron(
        ui.painter(),
        egui::pos2(r.right() - MENU_PAD - 4.0, r.center().y),
        t,
        p.text3.lerp_to_gamma(p.ink, lit),
    );
    focus_ring(ui, &row, r, theme::ROW_RADIUS, p);
    row
}

/// Provedor ainda não conectado: logo e nome apagados; com o destaque, aparece "Conectar".
fn connect_row(
    ui: &mut Ui,
    p: &Palette,
    m: &Meta,
    logos: &HashMap<&'static str, Logo>,
    hot: bool,
) -> egui::Response {
    let (r, row) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), theme::ROW_H),
        Sense::click(),
    );
    ax_btn(&row, &format!("Conectar {}", m.name));
    let shape = egui::Rect::from_min_max(egui::pos2(r.left() + NEST, r.top()), r.max);
    let lit = row_fill(ui, p, shape, &row, hot);
    row_logo(
        ui,
        r,
        shape.left(),
        14.0,
        m,
        logos,
        p.text3.lerp_to_gamma(p.text2, lit),
    );
    paint_elided(
        ui.painter(),
        egui::pos2(shape.left() + MENU_PAD + NEST, r.center().y),
        m.name,
        FontId::proportional(theme::FS_UI),
        p.text2.lerp_to_gamma(p.ink, lit),
        shape.width() - 120.0,
    );
    if lit > 0.0 {
        let g = measure_text(
            ui.painter(),
            "Conectar",
            FontId::proportional(theme::FS_CAPTION),
        );
        let br = egui::Rect::from_min_size(
            egui::pos2(r.right() - 6.0 - g.size().x - 16.0, r.center().y - 11.0),
            Vec2::new(g.size().x + 16.0, 22.0),
        );
        rect_box(
            ui.painter(),
            br,
            theme::RADIUS_S,
            p.raised.gamma_multiply(lit),
            Stroke::new(1.0, p.border_strong.gamma_multiply(lit)),
        );
        ui.painter()
            .galley(br.center() - g.size() / 2.0, g, p.ink.gamma_multiply(lit));
    }
    focus_ring(ui, &row, shape, theme::ROW_RADIUS, p);
    row
}

pub(super) fn pulse_row(
    ui: &mut Ui,
    p: &Palette,
    pulse: f32,
    add: impl FnOnce(&mut Ui) -> egui::Response,
) {
    let glow = ui.painter().add(egui::Shape::Noop);
    let resp = add(ui);
    if pulse > 0.0 {
        ui.painter().set(
            glow,
            egui::Shape::rect_filled(
                resp.rect.expand2(Vec2::new(8.0, 3.0)),
                CornerRadius::same(theme::BUTTON_RADIUS),
                p.success.gamma_multiply(0.10 * pulse),
            ),
        );
    }
}

pub(super) fn confirm_or_menu(
    ui: &mut Ui,
    p: &Palette,
    confirm_left: Option<Duration>,
    confirm_tip: &str,
    menu_body: impl FnOnce(&mut Ui),
) -> bool {
    if let Some(left) = confirm_left {
        ui.ctx().request_repaint_after(left);
        Btn::new("Confirmar", Kind::Danger)
            .small()
            .show(ui, p)
            .on_hover_text(confirm_tip)
            .clicked()
    } else {
        let dots = icon_button(ui, "⋯", "Mais opções", p);
        egui::Popup::menu(&dots).show(|ui| {
            ui.set_width(ACTION_MENU_W);
            menu_body(ui);
        });
        false
    }
}

pub(super) fn lbl_s(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    ui.label(RichText::new(text).size(theme::FS_SMALL).color(color))
}

pub(super) fn small_wrap(ui: &mut Ui, p: &Palette, text: &str) {
    wrap_label(
        ui,
        text,
        FontId::proportional(theme::FS_SMALL),
        p.text2,
        false,
    );
}

/// Caixa interna dos painéis (login em andamento, formulário de chave, modelos).
fn inset(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        // Um tom diferente do cartão: no claro o cartão é branco, então a caixa fica cinza.
        .fill(if p.dark { p.page } else { p.surface })
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

pub(super) fn hairline(ui: &mut Ui, p: &Palette) {
    ui.add_space(theme::SPACE_XS);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.border);
    ui.add_space(theme::SPACE_XS);
}

/// Ponto de estado (verde conectado, vermelho desconectado) ou o spinner de "em andamento".
pub(super) fn status_mark(ui: &mut Ui, ok: bool, color: Color32, busy: bool, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
    if busy {
        spinner(ui, r.center(), 4.5, p.text2);
    } else if ok || color == p.danger {
        paint_icon(
            ui.painter(),
            r.center(),
            if ok { "ok" } else { "fail" },
            13.5,
            color,
        );
    } else {
        // Ainda não ligado (não é erro): só um anel vazio.
        ui.painter()
            .circle_stroke(r.center(), 5.0, Stroke::new(1.3, color));
    }
}

fn provider_row(ui: &mut Ui, cx: &mut RowCx, m: &Meta) {
    let p = cx.p;
    let pr = m.login;
    let id = Id::unique(("provedor", m.store_key));
    let connected = cx.acc.is_connected(pr);
    let active = cx.acc.active == Some(pr);
    let flow = cx.acc.flow.as_ref().filter(|f| f.provider == pr);
    let form = cx.key.as_ref().is_some_and(|(k, _)| *k == pr);
    let error = cx
        .acc
        .error
        .as_ref()
        .filter(|(e, _)| *e == pr)
        .map(|(_, text)| text.as_str());
    let pulse = cx
        .acc
        .pulse
        .filter(|(q, _)| *q == pr)
        .map_or(0.0, |(_, t)| {
            1.0 - (t.elapsed().as_secs_f32() / PULSE.as_secs_f32()).min(1.0)
        });

    pulse_row(ui, &p, pulse, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(48.0);
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(SETTINGS_TILE), Sense::hover());
            provider_tile(ui, tile, m, cx, pulse);
            ui.add_space(theme::SPACE_XS);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(m.name).font(theme::medium(theme::FS_UI)));
                    let t = anim(ui, id.with("em-uso"), active);
                    if t > 0.0 {
                        pill(ui, "Em uso", p.text2, t);
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    // Não conectado não é erro: fica em cinza. Como em Agentes, só o ícone ganha o
                    // verde; o texto de "tudo certo" fica neutro.
                    let on = anim(ui, id.with("conectado"), connected);
                    let color = p.text3.lerp_to_gamma(p.success, on);
                    let word_color = p.text3.lerp_to_gamma(p.text2, on);
                    let (word, word_color) = match flow.map(|f| &f.stage) {
                        Some(Stage::Saving) => ("Guardando a chave…", p.text2),
                        Some(_) => ("Conectando…", p.text2),
                        None if connected => ("Conectado", word_color),
                        None => ("Não conectado", word_color),
                    };
                    status_mark(ui, connected, color, flow.is_some(), &p);
                    lbl_s(ui, word, word_color);
                    ui.add_space(theme::SPACE_M);
                    lbl_s(ui, m.plan, p.text3);
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(f) = flow {
                    if f.stage != Stage::Saving && btn_sm(ui, "Cancelar", Kind::Ghost, &p).clicked()
                    {
                        cx.acts.push(Act::Cancel);
                    }
                } else if form {
                    // As ações ficam no formulário logo abaixo.
                } else if connected {
                    let left = cx
                        .ask
                        .filter(|(q, _)| *q == pr)
                        .and_then(|(_, t)| CONFIRM_FOR.checked_sub(t.elapsed()));
                    if confirm_or_menu(
                        ui,
                        &p,
                        left,
                        "Apaga o login guardado deste provedor",
                        |ui| {
                            if menu_danger(ui, &p, "plug", "Desconectar")
                                .on_hover_text("Pede confirmação antes de apagar o login")
                                .clicked()
                            {
                                cx.acts.push(Act::AskDisconnect(pr));
                            }
                        },
                    ) {
                        cx.acts.push(Act::Disconnect(pr));
                    }
                    if !active
                        && btn_sm(ui, "Usar", Kind::Secondary, &p)
                            .on_hover_text("Usar este provedor nas conversas do Slim")
                            .clicked()
                    {
                        cx.acts.push(Act::Use(pr));
                    }
                } else if btn_sm(ui, "Conectar", Kind::Secondary, &p).clicked() {
                    cx.acts.push(Act::Connect(pr));
                }
            });
        })
        .response
    });

    let models = active && connected && flow.is_none() && !form;
    let fast_mode = m.login == LoginProvider::Anthropic && connected && flow.is_none() && !form;
    eased_collapse(
        ui,
        id.with("painel"),
        flow.is_some() || form || error.is_some() || models || fast_mode,
        |ui| {
            ui.horizontal(|ui| {
                ui.add_space(PANEL_INDENT);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add_space(theme::SPACE_XXS);
                    if let Some(f) = flow.filter(|f| f.stage != Stage::Saving) {
                        browser_panel(ui, cx, m, f);
                    }
                    if form {
                        key_panel(ui, cx, m, flow.is_some(), error);
                    } else if let Some(text) = error {
                        inset(ui, &p, |ui| error_line(ui, &p, text));
                    }
                    if fast_mode {
                        inset(ui, &p, |ui| {
                            let mut on = cx.anthropic_fast;
                            if switch_row(
                                ui,
                                &p,
                                "Fast Mode (2× custo)",
                                "Acelera a geração em modelos Claude Opus compatíveis na API oficial (até 2,5× mais rápido, com custo 2× por token).",
                                &mut on,
                            ) {
                                cx.acts.push(Act::SetAnthropicFast(on));
                            }
                        });
                    }
                    if models {
                        models_panel(ui, cx, m);
                    }
                    ui.add_space(theme::SPACE_XS);
                });
            });
        },
    );
}

fn browser_panel(ui: &mut Ui, cx: &mut RowCx, m: &Meta, flow: &accounts::Flow) {
    let p = cx.p;
    inset(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let (title, detail) = match &flow.stage {
            Stage::Browser { .. } => (
                "Conclua o login no navegador",
                format!(
                    "Uma página de {} foi aberta. Quando você confirmar por lá, esta tela atualiza sozinha.",
                    m.name
                ),
            ),
            _ => (
                "Abrindo o navegador…",
                "O Slim está preparando o endereço de login.".to_string(),
            ),
        };
        ui.label(RichText::new(title).font(theme::medium(theme::FS_UI)));
        small_wrap(ui, &p, &detail);
        if !flow.note.is_empty() {
            small_wrap(ui, &p, &flow.note);
        }
        if let Stage::Browser { url, code } = &flow.stage {
            if code.as_deref() == Some("__MANUAL_CODE__") {
                let id = Id::unique(("agy-manual-code", m.store_key));
                let mut draft = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
                ui.add_space(theme::SPACE_XXS);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 96.0).max(160.0);
                    let field = settings_text_field(
                        ui,
                        &p,
                        id,
                        &mut draft,
                        "Cole o código ou a URL de retorno…",
                        w,
                        false,
                    );
                    let ready = !draft.trim().is_empty();
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let clicked = ui
                        .add_enabled_ui(ready, |ui| {
                            btn_sm(ui, "Confirmar", Kind::Primary, &p).clicked()
                        })
                        .inner;
                    if ready && (clicked || enter) {
                        cx.acts.push(Act::SubmitCode(std::mem::take(&mut draft)));
                    }
                });
                ui.data_mut(|d| d.insert_temp(id, draft));
            } else if let Some(code) = code {
                ui.horizontal(|ui| {
                    lbl_s(ui, "Código para digitar:", p.text2);
                    kbd(ui, code, &p);
                    if icon_button(ui, "⧉", "Copiar o código", &p).clicked() {
                        cx.acts.push(Act::Copy(code.clone(), "Código copiado."));
                    }
                });
            }
            ui.add_space(theme::SPACE_XXS);
            ui.horizontal(|ui| {
                if btn_sm(ui, "Abrir de novo", Kind::Secondary, &p)
                    .on_hover_text("Abre a página de login outra vez")
                    .clicked()
                {
                    cx.acts.push(Act::Open(url.clone()));
                }
                if btn_sm(ui, "Copiar link", Kind::Ghost, &p).clicked() {
                    cx.acts
                        .push(Act::Copy(url.clone(), "Link de login copiado."));
                }
            });
        }
    });
}

/// Linha de erro com ícone vermelho em Configurações; configurável para cor e seleção do texto.
pub(super) fn error_line_with(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    text_color: Color32,
    selectable: bool,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
        paint_icon(ui.painter(), r.center(), "alert", 13.0, p.danger);
        ui.add(
            egui::Label::new(RichText::new(text).size(theme::FS_SMALL).color(text_color))
                .wrap()
                .selectable(selectable),
        );
    });
}

/// Erro dentro da caixa do provedor: só o ícone em vermelho; o texto fica legível, em cinza.
fn error_line(ui: &mut Ui, p: &Palette, text: &str) {
    error_line_with(ui, p, text, p.text2, true);
}

/// Campo de texto compacto com moldura própria para painéis em Configurações (chave de API e MCP).
pub(super) fn settings_text_field(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    text: &mut String,
    hint: &str,
    width: f32,
    password: bool,
) -> egui::Response {
    let focused = anim(ui, id.with("foco"), ui.memory(|m| m.has_focus(id)));
    egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border.lerp_to_gamma(p.accent, focused)))
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .inner_margin(Margin::symmetric(8, 0))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .password(password)
                    .frame(egui::Frame::NONE)
                    .desired_width((width - 18.0).max(80.0))
                    .min_size(Vec2::new(0.0, theme::BUTTON_HEIGHT_SM - 2.0))
                    .hint_text(RichText::new(hint).color(p.text3))
                    .align(egui::Align2::LEFT_CENTER),
            )
        })
        .inner
}

fn key_panel(ui: &mut Ui, cx: &mut RowCx, m: &Meta, saving: bool, error: Option<&str>) {
    let p = cx.p;
    inset(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(
            RichText::new(format!("Chave de API de {}", m.name)).font(theme::medium(theme::FS_UI)),
        );
        ui.horizontal(|ui| {
            let save =
                Btn::new(if saving { "Guardando…" } else { "Salvar" }, Kind::Primary).small();
            let cancel = Btn::new("Cancelar", Kind::Ghost).small();
            let field_w = (ui.available_width()
                - save.width(ui)
                - cancel.width(ui)
                - 2.0 * ui.spacing().item_spacing.x)
                .max(120.0);
            let Some((_, text)) = cx.key.as_mut() else {
                return;
            };
            // Moldura própria: sobre o fundo do painel, o campo padrão ficaria sem contorno.
            let field_id = Id::unique(("chave-api", m.store_key));
            let field = ui
                .add_enabled_ui(!saving, |ui| {
                    settings_text_field(ui, &p, field_id, text, "Cole a chave aqui", field_w, true)
                })
                .inner;
            if std::mem::take(cx.focus_key) {
                field.request_focus();
            }
            let ready = !text.trim().is_empty() && !saving;
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let clicked = ui
                .add_enabled_ui(ready, |ui| save.show(ui, &p).clicked())
                .inner;
            if ready && (clicked || enter) {
                cx.acts.push(Act::SaveKey);
            }
            if cancel.show(ui, &p).clicked() {
                cx.acts.push(Act::Cancel);
            }
        });
        if let Some(text) = error {
            error_line(ui, &p, text);
        }
        lbl_s(
            ui,
            "Fica guardada só neste computador, no arquivo de login do Slim.",
            p.text2,
        );
    });
}

fn models_panel(ui: &mut Ui, cx: &mut RowCx, m: &Meta) {
    let p = cx.p;
    let pr = m.login;
    let default = cx.acc.default_model.as_deref();
    if !m.catalog {
        let text = match default {
            Some(d) => format!(
                "Aceita qualquer modelo do provedor: escreva o nome no seletor de modelo do projeto. Sem escolha, o Slim usa {d}."
            ),
            None => "Aceita qualquer modelo do provedor: escreva o nome no seletor de modelo do projeto.".to_string(),
        };
        small_wrap(ui, &p, &text);
        return;
    }
    let loading = cx.acc.loading.is_some_and(|(l, _)| l == pr);
    let catalog = cx.acc.catalog(pr);
    inset(ui, &p, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Modelos").font(theme::medium(theme::FS_UI)));
            let summary = match (catalog, loading) {
                (Some(c), true) => format!(
                    "{}, atualizando…",
                    plural(c.models.len(), "modelo", "modelos")
                ),
                (Some(c), false) => format!(
                    "{}, {}",
                    plural(c.models.len(), "modelo", "modelos"),
                    c.source.label()
                ),
                (None, true) => "carregando…".to_string(),
                (None, false) => "lista ainda não carregada".to_string(),
            };
            lbl_s(ui, &summary, p.text3);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if loading {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    spinner(ui, r.center(), 6.0, p.text2);
                } else if icon_link(ui, "↻", "Recarregar a lista", &p)
                    .on_hover_text("Busca os modelos do provedor de novo")
                    .clicked()
                {
                    cx.acts.push(Act::Refresh(pr));
                }
            });
        });
        let Some(catalog) = catalog.filter(|c| !c.models.is_empty()) else {
            return;
        };
        // Sem rolagem própria (quem rola é a página): os primeiros modelos e um link para o resto.
        let all_id = Id::unique(("modelos-todos", m.store_key));
        let all = temp_flag(ui, all_id);
        let total = catalog.models.len();
        let shown = if all { total } else { total.min(MODELS_SHOWN) };
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for model in &catalog.models[..shown] {
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), MODEL_ROW),
                    Sense::click(),
                );
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let h = hover_anim(ui, &resp);
                if h > 0.0 {
                    rect_fill(ui.painter(), r, theme::RADIUS_S, p.hover.gamma_multiply(h));
                }
                let ctx_label = accounts::context_label(model.context_tokens);
                let right = paint_text(
                    ui.painter(),
                    egui::pos2(r.right() - 6.0, r.center().y),
                    egui::Align2::RIGHT_CENTER,
                    &ctx_label,
                    FontId::proportional(theme::FS_SMALL),
                    p.text3,
                );
                let max_w = right.left() - r.left() - 16.0;
                let name = paint_elided(
                    ui.painter(),
                    egui::pos2(r.left() + 4.0, r.center().y),
                    &model.name,
                    FontId::proportional(theme::FS_UI),
                    p.ink,
                    max_w * 0.6,
                );
                let mut x = name.right() + 10.0;
                if default == Some(model.id.as_str()) {
                    let tag = paint_tag(
                        ui.painter(),
                        egui::pos2(x, r.center().y),
                        "Padrão",
                        p.text2,
                        p.border,
                    );
                    x = tag.right() + 10.0;
                }
                if model.id != model.name && right.left() - x > 40.0 {
                    paint_elided(
                        ui.painter(),
                        egui::pos2(x, r.center().y),
                        &model.id,
                        FontId::monospace(theme::MONO_SMALL),
                        p.text3,
                        right.left() - x - 12.0,
                    );
                }
                focus_ring(ui, &resp, r, theme::RADIUS_S, &p);
                if hand(resp)
                    .on_hover_text(format!("{}\nClique para copiar o ID do modelo", model.id))
                    .clicked()
                {
                    cx.acts
                        .push(Act::Copy(model.id.clone(), "ID do modelo copiado."));
                }
            }
        });
        if total > MODELS_SHOWN {
            let label = if all {
                "Mostrar menos".to_string()
            } else {
                format!("Mostrar os {total} modelos")
            };
            if text_link(ui, &label, theme::FS_SMALL, &p).clicked() {
                set_temp(ui.ctx(), all_id, !all);
            }
        }
    });
}

fn provider_rows(ui: &mut Ui, cx: &mut RowCx, list: &[&Meta]) {
    for (n, m) in list.iter().enumerate() {
        if n > 0 {
            hairline(ui, &cx.p);
        }
        provider_row(ui, cx, m);
    }
}

impl App {
    pub(super) fn ensure_logos(&mut self, ctx: &egui::Context) {
        if !self.logos.is_empty() {
            return;
        }
        let options = egui::TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..egui::TextureOptions::LINEAR
        };
        #[cfg(test)]
        {
            type CachedLogos = Vec<(&'static str, egui::ColorImage, egui::Rect)>;
            static DECODED_LOGOS: std::sync::OnceLock<CachedLogos> = std::sync::OnceLock::new();
            let decoded = DECODED_LOGOS.get_or_init(|| {
                LOGO_FILES
                    .iter()
                    .filter_map(|&(name, bytes)| {
                        let image = decode_mask(bytes)?;
                        let uv = ink_square(&image);
                        Some((name, image, uv))
                    })
                    .collect()
            });
            for &(name, ref image, uv) in decoded {
                let tex = ctx.load_texture(format!("logo-{name}"), image.clone(), options);
                self.logos.insert(name, Logo { tex, uv });
            }
        }
        #[cfg(not(test))]
        for (name, bytes) in LOGO_FILES {
            if let Some(image) = decode_mask(bytes) {
                let uv = ink_square(&image);
                let tex = ctx.load_texture(format!("logo-{name}"), image, options);
                self.logos.insert(name, Logo { tex, uv });
            }
        }
    }

    /// Abre as Configurações direto na aba de provedores.
    pub fn open_providers(&mut self) {
        self.dlg.settings_tab = SettingsTab::Providers;
        self.open_settings();
    }

    /// Só para a foto de conferência: estados de exemplo, sem tocar no login de verdade.
    pub fn demo_providers(&mut self, view: &str) {
        self.accounts = Accounts::demo(view);
        self.open_providers();
    }

    /// Dá para recarregar a lista de modelos deste provedor agora?
    fn can_refresh(&self, m: &Meta) -> bool {
        m.catalog
            && (self.accounts.active == Some(m.login) || m.login != LoginProvider::OpenAiCodex)
    }

    pub(super) fn connected_providers(&self) -> Vec<&'static Meta> {
        let mut list: Vec<&'static Meta> = PROVIDERS
            .iter()
            .filter(|m| self.accounts.is_connected(m.login))
            .collect();
        list.sort_by_key(|m| self.accounts.active != Some(m.login));
        list
    }

    /// Abas horizontais deslizantes dos provedores conectados (quando há 2+ conectados e sem busca).
    /// Trocar de provedor desliza a pastilha suavemente sem fazer o menu inteiro pular de altura.
    pub(super) fn slim_provider_tabs(&mut self, ui: &mut Ui, left: bool, right: bool) {
        self.accounts.ensure_status();
        self.ensure_logos(ui.ctx());
        let connected = self.connected_providers();
        if connected.len() < 2 {
            return;
        }
        let p = self.theme.palette;
        let current = self
            .model_menu
            .open
            .filter(|pr| connected.iter().any(|m| m.login == *pr))
            .unwrap_or(connected[0].login);
        let cur_idx = connected
            .iter()
            .position(|m| m.login == current)
            .unwrap_or(0);
        let mut next_idx: Option<usize> = if left {
            Some((cur_idx + connected.len() - 1) % connected.len())
        } else if right {
            Some((cur_idx + 1) % connected.len())
        } else {
            None
        };

        const INSET: f32 = 3.0;
        const H: f32 = 30.0;
        const LOGO_S: f32 = 12.5;
        /// Lugar do recarregar, no fim da faixa.
        const REFRESH_W: f32 = 28.0;
        let open = connected[cur_idx];
        let loading = self.accounts.loading.is_some_and(|(l, _)| l == open.login);
        let can_refresh = self.can_refresh(open);
        // O lugar fica reservado se algum provedor recarrega: trocar de aba não muda a largura das abas.
        let side = if connected.iter().any(|m| self.can_refresh(m)) {
            REFRESH_W
        } else {
            0.0
        };
        let avail_w = ui.available_width() - side;
        let font = FontId::proportional(theme::FS_CAPTION);
        let galleys: Vec<_> = connected
            .iter()
            .map(|m| measure_text(ui.painter(), short_provider_name(m), font.clone()))
            .collect();
        let pad_x = 8.0;
        let natural: Vec<f32> = connected
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let dot = if self.accounts.active == Some(m.login) {
                    7.0
                } else {
                    0.0
                };
                pad_x * 2.0 + LOGO_S + 5.0 + galleys[i].size().x + dot
            })
            .collect();
        let sum_w: f32 = natural.iter().sum();
        let fits = sum_w + 2.0 * INSET <= avail_w;

        let draw_strip = |ui: &mut Ui, next_idx: &mut Option<usize>| {
            let track_w = if fits { avail_w } else { sum_w + 2.0 * INSET };
            let extra = if fits {
                ((track_w - 2.0 * INSET - sum_w) / connected.len() as f32).max(0.0)
            } else {
                0.0
            };
            let (track, _) = ui.allocate_exact_size(Vec2::new(track_w, H), Sense::hover());
            let mut x = track.left() + INSET;
            let rects: Vec<egui::Rect> = natural
                .iter()
                .map(|w| {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(x, track.top() + INSET),
                        Vec2::new(w + extra, H - 2.0 * INSET),
                    );
                    x += w + extra;
                    r
                })
                .collect();
            ui.painter().add(theme::well(track, theme::ROW_RADIUS, &p));
            let brand_tint = theme::hue(theme::tag_hue(open.store_key), &p);
            let tab_id = Id::unique("provedor-aba");
            let tr_r = ease_to(
                ui.ctx(),
                tab_id.with("cr"),
                f32::from(brand_tint.r()),
                theme::MOTION_MOVE,
            );
            let tr_g = ease_to(
                ui.ctx(),
                tab_id.with("cg"),
                f32::from(brand_tint.g()),
                theme::MOTION_MOVE,
            );
            let tr_b = ease_to(
                ui.ctx(),
                tab_id.with("cb"),
                f32::from(brand_tint.b()),
                theme::MOTION_MOVE,
            );
            let smooth_tint = Color32::from_rgb(
                tr_r.round().clamp(0.0, 255.0) as u8,
                tr_g.round().clamp(0.0, 255.0) as u8,
                tr_b.round().clamp(0.0, 255.0) as u8,
            );
            let track_wash = if p.dark { 0.10 } else { 0.06 };
            let clipped_track = ui.painter_at(track.shrink(1.0));
            paint_horizontal_gradient(
                &clipped_track,
                track.shrink(1.0),
                smooth_tint.gamma_multiply(track_wash * 0.5),
                smooth_tint.gamma_multiply(track_wash * 1.2),
            );
            let ghosts = ui.painter().add(egui::Shape::Noop);
            let target = rects[cur_idx];
            let pill_left = track.left()
                + ease_to(
                    ui.ctx(),
                    tab_id.with("l"),
                    target.left() - track.left(),
                    theme::MOTION_MOVE,
                );
            let pill_w = ease_to(
                ui.ctx(),
                tab_id.with("w"),
                target.width(),
                theme::MOTION_MOVE,
            );
            let pill = egui::Rect::from_min_size(
                egui::pos2(pill_left, target.top()),
                Vec2::new(pill_w, target.height()),
            );
            let radius = theme::ROW_RADIUS - 2;
            let cr = CornerRadius::same(radius);
            let shadow = egui::epaint::Shadow {
                offset: [0, 2],
                blur: 6,
                spread: 0,
                color: Color32::from_black_alpha(if p.dark { 0x7c } else { 0x1e }),
            };
            ui.painter().add(shadow.as_shape(pill, cr));
            ui.painter().rect_filled(pill, cr, theme::raised_fill(&p));
            let pill_wash = if p.dark { 0.16 } else { 0.09 };
            let clipped_pill = ui.painter_at(pill.shrink(1.0));
            paint_horizontal_gradient(
                &clipped_pill,
                pill.shrink(1.0),
                smooth_tint.gamma_multiply(pill_wash * 0.6),
                smooth_tint.gamma_multiply(pill_wash),
            );
            ui.painter().rect_stroke(
                pill,
                cr,
                Stroke::new(
                    1.0,
                    p.border
                        .lerp_to_gamma(smooth_tint.gamma_multiply(0.5), 0.45),
                ),
                egui::StrokeKind::Inside,
            );
            if p.dark {
                let inset = f32::from(radius);
                ui.painter().line_segment(
                    [
                        egui::pos2(pill.left() + inset, pill.top() + 1.0),
                        egui::pos2(pill.right() - inset, pill.top() + 1.0),
                    ],
                    Stroke::new(1.0, Color32::from_white_alpha(0x1a)),
                );
            }
            let mut under = Vec::new();
            for (i, (m, galley)) in connected.iter().zip(galleys).enumerate() {
                let r = rects[i];
                let resp = ui.interact(r, tab_id.with(m.store_key), Sense::click());
                let on = i == cur_idx;
                let active_global = self.accounts.active == Some(m.login);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, m.name));
                if resp.clicked() && !on {
                    *next_idx = Some(i);
                }
                let h = hover_anim(ui, &resp);
                if !on {
                    let fill = seg_ghost(&p, h, resp.is_pointer_button_down_on());
                    if fill.a() > 0 {
                        under.push(egui::Shape::rect_filled(
                            pressed(ui, &resp, r),
                            CornerRadius::same(radius),
                            fill,
                        ));
                    }
                }
                let ink = if on {
                    p.ink
                } else {
                    p.text2.lerp_to_gamma(p.ink, h)
                };
                let dot_w = if active_global { 7.0 } else { 0.0 };
                let inner_w = LOGO_S + 5.0 + galley.size().x + dot_w;
                let mut cx = r.center().x - inner_w / 2.0;
                paint_provider_logo(
                    ui.painter(),
                    egui::Rect::from_min_size(
                        egui::pos2(cx, r.center().y - LOGO_S / 2.0),
                        Vec2::splat(LOGO_S),
                    ),
                    m,
                    &self.logos,
                    ink,
                );
                cx += LOGO_S + 5.0;
                galley_mid_y(ui.painter(), cx, r.center().y, galley.clone(), ink);
                if active_global {
                    ui.painter().circle_filled(
                        egui::pos2(cx + galley.size().x + 4.5, r.center().y),
                        2.1,
                        p.success,
                    );
                }
                focus_ring(ui, &resp, r, radius, &p);
                let tip = if active_global {
                    format!("{} (em uso)", m.name)
                } else {
                    format!("Ver modelos de {}", m.name)
                };
                hand(resp).on_hover_text(tip);
            }
            ui.painter().set(ghosts, egui::Shape::Vec(under));
        };

        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if fits {
                draw_strip(ui, &mut next_idx);
            } else {
                egui::ScrollArea::horizontal()
                    .id_salt("provedor-abas-scroll")
                    .max_width(avail_w)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| draw_strip(ui, &mut next_idx));
            }
            if side > 0.0 {
                let (r, _) = ui.allocate_exact_size(Vec2::new(side, H), Sense::hover());
                refresh = refresh_control(
                    ui,
                    &p,
                    egui::pos2(r.right() - MENU_PAD - 2.0, r.center().y),
                    open,
                    loading,
                    can_refresh,
                );
            }
        });
        if refresh {
            self.accounts.refresh_models(open.login);
        }
        ui.add_space(theme::SPACE_XS);

        if let Some(ni) = next_idx {
            let dir = if ni > cur_idx { 1.0 } else { -1.0 };
            self.model_menu.open = Some(connected[ni].login);
            self.model_menu.nav.cursor = None;
            self.model_menu.tab_anim = Some((ui.input(|i| i.time), dir));
        }
    }

    fn model_menu_row(
        ui: &mut Ui,
        p: &Palette,
        nav: &mut ListNav,
        model: &accounts::Model,
        trailing: &str,
        selected: bool,
    ) -> bool {
        let shown = if model.name.is_empty() {
            &model.id
        } else {
            &model.name
        };
        let row = MenuRow {
            title: shown,
            trailing,
            selected,
            ..MenuRow::default()
        };
        let (hit, resp) = nav_row(ui, p, nav, row);
        if shown != &model.id {
            resp.on_hover_text(&model.id);
        }
        hit
    }

    /// Dentro do menu "modelo": quando sem busca, mostra os modelos do provedor selecionado nas abas
    /// (com transição suave ao alternar) e "Conectar outro provedor" recolhido abaixo. Com busca (`q`),
    /// filtra todos os provedores conectados juntos, agrupados por provedor.
    pub(super) fn slim_model_list(
        &mut self,
        ui: &mut Ui,
        q: &str,
        chosen: Option<(Option<LoginProvider>, &str)>,
        exact: &mut bool,
        found: &mut bool,
    ) -> Option<(Option<LoginProvider>, String)> {
        let p = self.theme.palette;
        self.accounts.ensure_status();
        self.accounts.load_missing_catalogs();
        self.ensure_logos(ui.ctx());
        if self.accounts.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let mut pick = None;
        let mut refresh = None;
        let connected = self.connected_providers();
        let others: Vec<&'static Meta> = PROVIDERS
            .iter()
            .filter(|m| !self.accounts.is_connected(m.login))
            .collect();

        if q.is_empty() {
            if let Some(&m) = self
                .model_menu
                .open
                .and_then(|pr| connected.iter().find(|m| m.login == pr))
                .or_else(|| connected.first())
            {
                let prov = m.login;
                let active = self.accounts.active == Some(prov);
                let loading = self.accounts.loading.is_some_and(|(l, _)| l == prov);
                let can_refresh = self.can_refresh(m);
                let matches: Vec<accounts::Model> = self
                    .accounts
                    .catalog(prov)
                    .map(|c| c.models.clone())
                    .unwrap_or_default();
                let mine = chosen.filter(|(cp, _)| *cp == Some(prov)).map(|(_, id)| id);
                let default = self.accounts.default_model.clone().filter(|_| active);
                let default_id = listed_default(default.as_deref(), &matches);

                let mut tab_alpha = 1.0f32;
                if let Some((since, _)) = self.model_menu.tab_anim {
                    if !self.store.settings.reduce_motion {
                        let t = anim_progress(ui.ctx(), since, 0.14);
                        tab_alpha = 0.35 + 0.65 * t;
                        if t >= 1.0 {
                            self.model_menu.tab_anim = None;
                        }
                    } else {
                        self.model_menu.tab_anim = None;
                    }
                }
                ui.scope(|ui| {
                    ui.multiply_opacity(tab_alpha);
                    if connected.len() == 1 {
                        if active_provider_bar(ui, &p, m, &self.logos, active, loading, can_refresh)
                        {
                            refresh = Some(prov);
                        }
                        ui.add_space(theme::SPACE_XXS);
                    }
                    if default_id.is_none() {
                        let row = MenuRow {
                            title: "Modelo padrão",
                            trailing: default.as_deref().unwrap_or(""),
                            selected: mine == Some(""),
                            ..MenuRow::default()
                        };
                        if nav_row(ui, &p, &mut self.model_menu.nav, row).0 {
                            pick = Some((Some(prov), String::new()));
                        }
                    }
                    for model in &matches {
                        let is_default = default_id == Some(model.id.as_str());
                        let mut note = accounts::context_label(model.context_tokens);
                        if is_default {
                            note = if note.is_empty() {
                                "padrão".to_string()
                            } else {
                                format!("padrão · {note}")
                            };
                        }
                        let selected =
                            mine == Some(model.id.as_str()) || (is_default && mine == Some(""));
                        if Self::model_menu_row(
                            ui,
                            &p,
                            &mut self.model_menu.nav,
                            model,
                            &note,
                            selected,
                        ) {
                            let id = if is_default {
                                String::new()
                            } else {
                                model.id.clone()
                            };
                            pick = Some((Some(prov), id));
                        }
                    }
                    if matches.is_empty() && !loading {
                        ui.horizontal(|ui| {
                            ui.add_space(MENU_PAD);
                            small_wrap(ui, &p, "Não foi possível carregar os modelos.");
                        });
                    }
                });
            }
        } else {
            for m in &connected {
                let prov = m.login;
                let matches: Vec<accounts::Model> = self
                    .accounts
                    .catalog(prov)
                    .map(|c| {
                        c.models
                            .iter()
                            .filter(|x| {
                                x.name.to_lowercase().contains(q) || x.id.to_lowercase().contains(q)
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                if matches.is_empty() {
                    continue;
                }
                *found = true;
                let mine = chosen.filter(|(cp, _)| *cp == Some(prov)).map(|(_, id)| id);
                group_label(ui, &p, m, &self.logos);
                for model in &matches {
                    *exact |= model.id.to_lowercase() == q;
                    let ctx = accounts::context_label(model.context_tokens);
                    if Self::model_menu_row(
                        ui,
                        &p,
                        &mut self.model_menu.nav,
                        model,
                        &ctx,
                        mine == Some(model.id.as_str()),
                    ) {
                        pick = Some((Some(prov), model.id.clone()));
                    }
                }
            }
        }
        if let Some(prov) = refresh {
            self.accounts.refresh_models(prov);
        }
        if !q.is_empty() || others.is_empty() {
            return pick;
        }
        if connected.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(MENU_PAD);
                small_wrap(
                    ui,
                    &p,
                    "Nenhum provedor conectado. Conecte um para o Slim responder.",
                );
            });
            ui.add_space(theme::SPACE_XS);
        } else {
            ui.add_space(theme::SPACE_XS);
            menu_rule(ui, &p);
            ui.add_space(theme::SPACE_XS);
        }
        let more_open = self.model_menu.more || connected.is_empty();
        let (i, hot) = self.model_menu.nav.row();
        let row = more_header(ui, &p, others.len(), "", more_open, hot);
        if self.model_menu.nav.track(ui, i, &row) {
            self.model_menu.more = !more_open;
        }
        let mut connect = false;
        let nav = &mut self.model_menu.nav;
        let logos = &self.logos;
        eased_collapse(ui, Id::unique("conectar-outro-provedor"), more_open, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(theme::SPACE_XXS);
            for m in &others {
                let (i, hot) = nav.row();
                let row = connect_row(ui, &p, m, logos, hot);
                connect |= nav.track(ui, i, &row);
            }
        });
        if connect {
            self.open_providers();
            ui.close();
        }
        pick
    }

    pub(super) fn settings_providers(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;
        self.accounts.ensure_status();
        self.accounts.models_for_picker();
        self.ensure_logos(ui.ctx());
        if std::mem::take(&mut self.accounts.call_back) {
            // A pessoa estava no navegador: traz o Slim Desktop de volta para ela ver o resultado.
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.accounts.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let mut key = self.accounts.key_form.clone();
        let mut cx = RowCx {
            p,
            acc: &self.accounts,
            logos: &self.logos,
            anthropic_fast: self.store.settings.anthropic_fast,
            key: &mut key,
            focus_key: &mut self.dlg.focus_key,
            ask: self.dlg.ask_disconnect,
            acts: Vec::new(),
        };

        let mut recheck = false;
        // Depois de conferir, o botão diz "Conferido" com um ✓ por um instante (a conferência é
        // rápida e acontece no mesmo quadro do clique).
        let checked_id = Id::unique("logins-conferidos");
        let now = ui.input(|i| i.time);
        let fresh = ui
            .data(|d| d.get_temp::<f64>(checked_id))
            .is_some_and(|at| now - at < CHECKED_FOR);
        if fresh {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        page_header(
            ui,
            &p,
            "Provedores",
            "Contas que o Slim usa para falar com os modelos. É o mesmo login do Slim no terminal.",
            |ui| {
                let (label, icon) = if fresh {
                    ("Conferido", ("✓", p.success))
                } else {
                    ("Conferir logins", ("↻", p.text2))
                };
                recheck = Btn::new(label, Kind::Ghost)
                    .small()
                    .icon(icon.0, icon.1)
                    .show(ui, &p)
                    .on_hover_text("Confere de novo quais contas estão conectadas")
                    .clicked();
            },
        );
        if recheck {
            cx.acts.push(Act::Recheck);
        }
        if let Some(text) = &cx.acc.trouble {
            option_group(ui, |ui| error_line(ui, &p, text));
            ui.add_space(theme::SPACE_L);
        } else if cx.acc.active.is_none() && cx.acc.flow.is_none() {
            option_group(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(ic("ⓘ").to_string())
                            .size(theme::FS_UI)
                            .color(p.text2),
                    );
                    small_wrap(
                        ui,
                        &p,
                        "Nenhum provedor em uso. Conecte um abaixo para o Slim poder responder.",
                    );
                });
            });
            ui.add_space(theme::SPACE_L);
        }
        // Em cima, as contas da pessoa (conectadas ou sendo conectadas agora); os outros
        // provedores ficam num grupo recolhido, abertos de saída só quando não há nenhuma.
        let (mine, others): (Vec<&'static Meta>, Vec<&'static Meta>) =
            PROVIDERS.iter().partition(|m| {
                let pr = m.login;
                cx.acc.is_connected(pr)
                    || cx.acc.flow.as_ref().is_some_and(|f| f.provider == pr)
                    || cx.key.as_ref().is_some_and(|(k, _)| *k == pr)
                    || cx.acc.error.as_ref().is_some_and(|(e, _)| *e == pr)
            });
        if !mine.is_empty() {
            settings_group(ui, &p, "Suas contas");
            option_group(ui, |ui| provider_rows(ui, &mut cx, &mine));
            ui.add_space(GROUP_GAP);
        }
        if !others.is_empty() {
            let open_id = Id::unique("outros-provedores");
            let open = mine.is_empty() || temp_flag(ui, open_id);
            let mut preview = others
                .iter()
                .take(3)
                .map(|m| m.name)
                .collect::<Vec<_>>()
                .join(", ");
            if others.len() > 3 {
                preview.push('…');
            }
            settings_group(ui, &p, "Outros provedores");
            option_group(ui, |ui| {
                if more_header(ui, &p, others.len(), &preview, open, false).clicked()
                    && !mine.is_empty()
                {
                    set_temp(ui.ctx(), open_id, !open);
                }
                eased_collapse(ui, open_id.with("conteudo"), open, |ui| {
                    for (title, method) in [
                        ("Entrar pelo navegador", Method::Browser),
                        ("Chave de API", Method::ApiKey),
                    ] {
                        let group: Vec<&Meta> = others
                            .iter()
                            .copied()
                            .filter(|m| m.method == method)
                            .collect();
                        if group.is_empty() {
                            continue;
                        }
                        hairline(ui, &p);
                        ui.add_space(theme::SPACE_S);
                        ui.horizontal(|ui| {
                            ui.add_space(MENU_PAD);
                            lbl_s(ui, title, p.text3);
                        });
                        provider_rows(ui, &mut cx, &group);
                    }
                });
            });
        }

        let acts = std::mem::take(&mut cx.acts);
        if key != self.accounts.key_form && self.accounts.key_form.is_some() {
            self.accounts.key_form = key;
        }
        for act in acts {
            self.dlg.ask_disconnect = None;
            match act {
                Act::Recheck => {
                    self.accounts.refresh_status();
                    if self.accounts.trouble.is_none() {
                        // A hora vem antes: `input` dentro de `data_mut` trava o contexto.
                        let now = ui.input(|i| i.time);
                        ui.data_mut(|d| d.insert_temp(checked_id, now));
                    }
                }
                Act::Connect(pr) => {
                    self.accounts.connect(pr);
                    self.dlg.focus_key = self.accounts.key_form.is_some();
                }
                Act::Cancel => self.accounts.cancel(),
                Act::SaveKey => self.accounts.save_key(),
                Act::SubmitCode(code) => self.accounts.submit_manual_code(code),
                Act::AskDisconnect(pr) => self.dlg.ask_disconnect = Some((pr, Instant::now())),
                Act::Disconnect(pr) => self.accounts.disconnect(pr),
                Act::Use(pr) => self.accounts.use_provider(pr),
                Act::Refresh(pr) => self.accounts.refresh_models(pr),
                Act::SetAnthropicFast(on) => {
                    self.store.settings.anthropic_fast = on;
                    self.save.dirty = true;
                }
                Act::Open(url) => {
                    let _ = open_url(&url);
                }
                Act::Copy(text, said) => {
                    ui.ctx().copy_text(text);
                    self.toast_with(said, ToastIcon::Ok, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_row_goes_away_only_when_the_default_is_listed() {
        let model = |id: &str| accounts::Model {
            id: id.into(),
            name: String::new(),
            context_tokens: 0,
            efforts: Vec::new(),
        };
        let models = [model("a"), model("b")];
        assert_eq!(listed_default(Some("b"), &models), Some("b"));
        assert_eq!(listed_default(Some("fora-da-lista"), &models), None);
        assert_eq!(
            listed_default(None, &models),
            None,
            "provedor que não está em uso: padrão desconhecido"
        );
    }

    #[test]
    fn every_embedded_logo_decodes_to_a_square_mask_with_ink() {
        for (name, bytes) in LOGO_FILES {
            let image = decode_mask(bytes).unwrap_or_else(|| panic!("{name} não decodificou"));
            assert_eq!(image.size, [96, 96], "{name}");
            let inked = image.pixels.iter().filter(|c| c.a() > 128).count();
            assert!(
                inked > 96 * 96 / 20 && inked < 96 * 96,
                "{name}: {inked} pontos pintados"
            );
        }
        for m in PROVIDERS.iter() {
            if let Some(logo) = m.logo {
                assert!(
                    LOGO_FILES.iter().any(|(n, _)| *n == logo),
                    "{} aponta para um logo que não existe",
                    m.name
                );
            }
        }
    }

    #[test]
    fn default_mark_is_five_clockwise_convex_pieces_inside_its_box() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::splat(18.0));
        for part in spark_parts(r) {
            assert!(part.iter().all(|q| r.expand(0.01).contains(*q)), "{part:?}");
            let n = part.len();
            let turns: Vec<f32> = (0..n)
                .map(|i| {
                    let (a, b, c) = (part[i], part[(i + 1) % n], part[(i + 2) % n]);
                    (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)
                })
                .collect();
            assert!(
                turns.iter().all(|t| *t > 0.0),
                "peça convexa e no sentido horário: {turns:?}"
            );
        }
    }

    #[test]
    fn ink_square_frames_the_painted_part_and_stays_square() {
        let mut image = egui::ColorImage::filled([100, 100], Color32::TRANSPARENT);
        for y in 40..60 {
            for x in 10..90 {
                image.pixels[y * 100 + x] = Color32::WHITE;
            }
        }
        let uv = ink_square(&image);
        assert!((uv.width() - uv.height()).abs() < 1e-4, "{uv:?}");
        assert!(
            (uv.width() - 0.832).abs() < 1e-3,
            "lado = maior medida da tinta + 4%: {uv:?}"
        );
        assert!(
            (uv.center().x - 0.5).abs() < 1e-4 && (uv.center().y - 0.5).abs() < 1e-4,
            "{uv:?}"
        );
        let empty = egui::ColorImage::filled([8, 8], Color32::TRANSPARENT);
        assert_eq!(
            ink_square(&empty),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
        );
        for (name, bytes) in LOGO_FILES {
            let uv = ink_square(&decode_mask(bytes).unwrap());
            assert!(uv.width() > 0.2 && uv.width() <= 1.1, "{name}: {uv:?}");
        }
    }

    #[test]
    fn only_web_addresses_would_be_opened() {
        assert!(is_web_url("https://auth.openai.com/oauth/authorize?x=1"));
        assert!(is_web_url("http://localhost:1455/callback"));
        for bad in [
            "",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "-a Calculator",
            "https://a b",
            " https://a",
        ] {
            assert!(!is_web_url(bad), "{bad:?}");
        }
    }
}
