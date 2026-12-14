//! Paleta grafite clara e escura. A cor fica para o mínimo (o vermelho de um erro, o verde de
//! um diff); as camadas da interface se separam por profundidade (fundo, superfície, peça
//! elevada) e a importância do texto por tons de cinza.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke, Visuals,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub page: Color32,
    pub sidebar: Color32,
    pub ink: Color32,
    /// Texto de leitura secundário: descrições, frases de apoio, rótulos.
    pub text2: Color32,
    /// Só tempo e metadado (horas, contagens, títulos de seção, dicas de campo).
    pub text3: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub control_border: Color32,
    pub highlight: Color32,
    pub hover: Color32,
    pub raised: Color32,
    pub menu: Color32,
    pub surface: Color32,
    pub accent: Color32,
    pub danger: Color32,
    /// Estados deliberados que pedem atenção sem serem erro (modo "Acesso total").
    pub warning: Color32,
    pub success: Color32,
    pub code_bg: Color32,
    /// O que chegou e ainda não foi visto (o ponto de não lida).
    pub info: Color32,
}

/// Paleta no meio do caminho entre `a` e `b` (troca de tema suave). `dark` já é o de destino.
pub fn mix(a: &Palette, b: &Palette, t: f32) -> Palette {
    let m = |x: Color32, y: Color32| x.lerp_to_gamma(y, t);
    Palette {
        dark: b.dark,
        page: m(a.page, b.page),
        sidebar: m(a.sidebar, b.sidebar),
        ink: m(a.ink, b.ink),
        text2: m(a.text2, b.text2),
        text3: m(a.text3, b.text3),
        border: m(a.border, b.border),
        border_strong: m(a.border_strong, b.border_strong),
        control_border: m(a.control_border, b.control_border),
        highlight: m(a.highlight, b.highlight),
        hover: m(a.hover, b.hover),
        raised: m(a.raised, b.raised),
        menu: m(a.menu, b.menu),
        surface: m(a.surface, b.surface),
        accent: m(a.accent, b.accent),
        danger: m(a.danger, b.danger),
        warning: m(a.warning, b.warning),
        success: m(a.success, b.success),
        code_bg: m(a.code_bg, b.code_bg),
        info: m(a.info, b.info),
    }
}

/// Oito tons discretos, um degrau mais escuros no claro: marcam o projeto (o ponto antes do nome),
/// a conta e o tipo de arquivo, sem disputar com o vermelho dos erros.
const HUES_LIGHT: [Color32; 8] = [
    Color32::from_rgb(0xb8, 0x5a, 0x56),
    Color32::from_rgb(0xb5, 0x7a, 0x34),
    Color32::from_rgb(0x8f, 0x85, 0x2c),
    Color32::from_rgb(0x46, 0x8a, 0x5e),
    Color32::from_rgb(0x35, 0x86, 0x88),
    Color32::from_rgb(0x46, 0x72, 0xb8),
    Color32::from_rgb(0x74, 0x60, 0xb8),
    Color32::from_rgb(0xa8, 0x58, 0x92),
];
const HUES_DARK: [Color32; 8] = [
    Color32::from_rgb(0xd6, 0x8d, 0x88),
    Color32::from_rgb(0xd6, 0xa5, 0x6c),
    Color32::from_rgb(0xc4, 0xbb, 0x6e),
    Color32::from_rgb(0x84, 0xbf, 0x95),
    Color32::from_rgb(0x74, 0xb9, 0xb9),
    Color32::from_rgb(0x84, 0xa7, 0xe0),
    Color32::from_rgb(0xa9, 0x95, 0xe0),
    Color32::from_rgb(0xd1, 0x8e, 0xc0),
];

/// O tom `n` (0..8) da paleta, no tema dado.
pub fn hue(n: usize, p: &Palette) -> Color32 {
    let set = if p.dark { &HUES_DARK } else { &HUES_LIGHT };
    set[n % set.len()]
}

/// O tom de um nome: sempre o mesmo para o mesmo nome (FNV-1a, sem acaso entre aberturas).
pub fn tag_hue(name: &str) -> usize {
    let mut h: u32 = 0x811c_9dc5;
    let mut buf = [0u8; 4];
    for ch in name.trim().chars().flat_map(char::to_lowercase) {
        for &b in ch.encode_utf8(&mut buf).as_bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
    }
    (h % 8) as usize
}

/// Cores do realce de código: palavra-chave, texto entre aspas, número, tipo e função.
pub struct Syntax {
    pub keyword: Color32,
    pub string: Color32,
    pub number: Color32,
    pub ty: Color32,
    pub func: Color32,
}

const SYNTAX_LIGHT: Syntax = Syntax {
    keyword: Color32::from_rgb(0x7a, 0x4f, 0xb5),
    string: Color32::from_rgb(0x2d, 0x70, 0x44),
    number: Color32::from_rgb(0x91, 0x52, 0x16),
    ty: Color32::from_rgb(0x2e, 0x74, 0x8c),
    func: Color32::from_rgb(0x3d, 0x63, 0xb0),
};
const SYNTAX_DARK: Syntax = Syntax {
    keyword: Color32::from_rgb(0xc0, 0x9c, 0xf0),
    string: Color32::from_rgb(0x9c, 0xcf, 0xa4),
    number: Color32::from_rgb(0xe3, 0xb0, 0x7c),
    ty: Color32::from_rgb(0x82, 0xc6, 0xd6),
    func: Color32::from_rgb(0x92, 0xb2, 0xf0),
};

pub fn syntax(p: &Palette) -> &'static Syntax {
    if p.dark { &SYNTAX_DARK } else { &SYNTAX_LIGHT }
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

pub const LIGHT: Palette = Palette {
    dark: false,
    page: Color32::from_rgb(0xfa, 0xfa, 0xfb),
    sidebar: Color32::from_rgb(0xf3, 0xf3, 0xf6),
    ink: Color32::from_rgb(0x0e, 0x0e, 0x10),
    text2: rgba(0x0e, 0x0e, 0x10, 0xb8),
    text3: rgba(0x0e, 0x0e, 0x10, 0x94),
    border: rgba(0x0e, 0x0e, 0x10, 0x17),
    border_strong: rgba(0x0e, 0x0e, 0x10, 0x33),
    control_border: rgba(0x0e, 0x0e, 0x10, 0x78),
    highlight: Color32::from_rgb(0xec, 0xec, 0xf0),
    hover: rgba(0x0e, 0x0e, 0x10, 0x0b),
    raised: Color32::WHITE,
    menu: Color32::WHITE,
    surface: Color32::from_rgb(0xf5, 0xf5, 0xf7),
    accent: Color32::from_rgb(0x3e, 0x3e, 0x45),
    danger: Color32::from_rgb(0xb0, 0x4a, 0x43),
    warning: Color32::from_rgb(0x8f, 0x6b, 0x24),
    success: Color32::from_rgb(0x2e, 0x76, 0x50),
    code_bg: Color32::from_rgb(0xf1, 0xf1, 0xf4),
    info: Color32::from_rgb(0x3b, 0x6f, 0xc4),
};

/// Escuro em grafite: a barra lateral é a camada mais funda, a página um degrau acima e as peças
/// (campo de mensagem, menus, escolhidos) sobem a partir dela. Destaque sem matiz: um cinza claro.
pub const DARK: Palette = Palette {
    dark: true,
    page: Color32::from_rgb(0x14, 0x14, 0x16),
    sidebar: Color32::from_rgb(0x10, 0x10, 0x12),
    ink: Color32::from_rgb(0xe6, 0xe6, 0xec),
    text2: rgba(0xf2, 0xf2, 0xf5, 0xb8),
    text3: rgba(0xf2, 0xf2, 0xf5, 0x8a),
    border: rgba(0xf2, 0xf2, 0xf5, 0x1e),
    border_strong: rgba(0xf2, 0xf2, 0xf5, 0x30),
    control_border: rgba(0xf2, 0xf2, 0xf5, 0x62),
    highlight: Color32::from_rgb(0x1c, 0x1c, 0x20),
    hover: rgba(0xf2, 0xf2, 0xf5, 0x0a),
    raised: Color32::from_rgb(0x27, 0x27, 0x2c),
    menu: Color32::from_rgb(0x1f, 0x1f, 0x23),
    surface: Color32::from_rgb(0x1b, 0x1b, 0x20),
    accent: Color32::from_rgb(0xc9, 0xc9, 0xd2),
    danger: Color32::from_rgb(0xcf, 0x7a, 0x72),
    warning: Color32::from_rgb(0xc4, 0xa4, 0x69),
    success: Color32::from_rgb(0x7d, 0xb8, 0x94),
    code_bg: Color32::from_rgb(0x1a, 0x1a, 0x1f),
    info: Color32::from_rgb(0x7a, 0xa5, 0xe8),
};

/// Cor de destaque forte para títulos e `**negrito**` no chat, abrindo folga tonal acima de `p.ink`.
pub const fn strong_ink(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_rgb(0xf7, 0xf7, 0xfa)
    } else {
        Color32::from_rgb(0x09, 0x09, 0x0b)
    }
}

pub const SIDEBAR_WIDTH: f32 = 296.0;
pub const SIDEBAR_MIN: f32 = 240.0;
pub const SIDEBAR_MAX: f32 = 400.0;
/// No macOS o conteúdo ocupa a janela inteira e a barra de título fica transparente por cima:
/// a faixa do alto (em pixels da tela) e a largura dos botões de fechar, minimizar e ampliar.
pub const TITLEBAR_PX: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };
pub const TRAFFIC_LIGHTS_PX: f32 = if cfg!(target_os = "macos") { 78.0 } else { 0.0 };
/// Painel da direita (arquivos, mudanças, terminal, swarm): largura padrão e mínima. A conversa,
/// no centro, nunca fica mais estreita que `CHAT_MIN`.
pub const PANEL_WIDTH: f32 = 520.0;
pub const PANEL_MIN: f32 = 320.0;
pub const CHAT_MIN: f32 = 420.0;
pub const TRANSCRIPT_MAX: f32 = 760.0;
/// Medida confortável de leitura para parágrafos, listas e citações (~70–78 caracteres/linha).
/// Blocos de código e tabelas continuam aproveitando toda a largura de `TRANSCRIPT_MAX`.
pub const PROSE_MAX: f32 = 680.0;
/// Escala de raios: XXS para fios e barras finas, XS para teclas, caixas de marcar e código no
/// meio do texto, S para peças miúdas (ícones, etiquetas), M para linhas, botões e campos, L para
/// cartões, menus e avisos, XL para o campo de mensagem e as janelas. Peça dentro de peça usa o
/// raio de fora menos o vão entre elas.
pub const RADIUS_XXS: u8 = 2;
pub const RADIUS_XS: u8 = 4;
pub const RADIUS_S: u8 = 6;
pub const RADIUS_M: u8 = 10;
const RADIUS_L: u8 = 14;
pub const RADIUS_XL: u8 = 18;
/// Pílulas e selos redondos: o raio é cortado na metade da altura da peça.
pub const RADIUS_FULL: u8 = u8::MAX;
pub const BUTTON_RADIUS: u8 = RADIUS_M;
pub const BUTTON_HEIGHT: f32 = 36.0;
pub const BUTTON_HEIGHT_SM: f32 = 28.0;
/// Cartões e avisos na página (nível plano: só a borda).
pub const CARD_RADIUS: u8 = RADIUS_L;
/// O respiro interno de todo cartão.
pub const CARD_PAD: Margin = Margin::symmetric(12, 10);
pub const ROW_RADIUS: u8 = RADIUS_M;
/// Caixas dentro da conversa (código, saída de ferramenta, diff, cartão de mudanças): um raio só.
pub const BLOCK_RADIUS: u8 = RADIUS_M;
/// Raios em cascata: menus 14 (com 4 px de margem) → linhas 10.
pub const COMPOSER_RADIUS: u8 = RADIUS_XL;
pub const MENU_RADIUS: u8 = RADIUS_L;
pub const MENU_MARGIN: i8 = 4;
/// Largura comum dos menus do campo de mensagem (modo e modelo).
pub const MENU_WIDTH: f32 = 360.0;
/// Três alturas de linha por papel: densa (árvore de arquivos, passos da conversa, mudanças,
/// títulos de seção), lista (sessões e linhas de menu) e controle (`BUTTON_HEIGHT`: campo, botão
/// e seletor segmentado).
pub const ROW_DENSE: f32 = 22.0;
/// Linha de menu simples (a altura de lista) e com descrição.
pub const ROW_H: f32 = LIST_STEP;
pub const ROW_H_DESC: f32 = 48.0;
/// Controles miúdos: 28 (botão pequeno e de ícone) e 32 (barra do campo de mensagem).
pub const ICON_BUTTON: f32 = 28.0;
/// Altura dos controles da barra do campo de mensagem (anexar, chips, enviar).
pub const CONTROL_H: f32 = 32.0;
/// Escala de espaçamento: 2, 4, 6, 8, 12, 16 e 24. Vãos e margens saem daqui, não de literais.
pub const SPACE_XXS: f32 = 2.0;
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_S: f32 = 6.0;
pub const SPACE_M: f32 = 8.0;
pub const SPACE_L: f32 = 12.0;
pub const SPACE_XL: f32 = 16.0;
pub const SPACE_XXL: f32 = 24.0;
/// Passo de uma linha de lista (sessões): a altura da linha mais o vão até a próxima.
pub const LIST_STEP: f32 = 28.0;
pub const LIST_GAP: f32 = SPACE_XXS;
pub const LIST_ROW: f32 = LIST_STEP - LIST_GAP;

/// Elevação em três níveis. Plano (cartões, blocos): só a borda. Flutuante (menus, avisos,
/// campo de mensagem): borda leve e esta sombra. Janela (diálogos): só a sombra maior.
pub fn shadow_float(p: &Palette) -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 0x50 } else { 0x16 }),
    }
}

pub fn shadow_modal(p: &Palette) -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: [0, 18],
        blur: 48,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 0x66 } else { 0x26 }),
    }
}

/// Fundo de uma peça elevada: um degrau acima de onde ela está (no claro, branco).
pub fn raised_fill(p: &Palette) -> Color32 {
    if p.dark {
        p.raised.lerp_to_gamma(p.ink, 0.05)
    } else {
        Color32::WHITE
    }
}

/// Peça elevada (o escolhido de um seletor, a aba e a sessão ativas): sombra curta embaixo, fundo
/// um degrau acima e, no escuro, um fio de luz no topo, como luz vindo de cima. As camadas se
/// separam assim, por profundidade, e não por cor.
pub fn raised(r: egui::Rect, radius: u8, p: &Palette) -> Vec<egui::Shape> {
    let cr = CornerRadius::same(radius);
    let shadow = egui::epaint::Shadow {
        offset: [0, 1],
        blur: 4,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 0x70 } else { 0x1c }),
    };
    let mut shapes = vec![
        shadow.as_shape(r, cr).into(),
        egui::epaint::RectShape::new(
            r,
            cr,
            raised_fill(p),
            Stroke::new(1.0, p.border),
            egui::StrokeKind::Inside,
        )
        .into(),
    ];
    if p.dark {
        let (y, inset) = (r.top() + 1.0, f32::from(radius));
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(r.left() + inset, y),
                egui::pos2(r.right() - inset, y),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(0x12)),
        ));
    }
    shapes
}

/// Trilha funda (o fundo dos seletores): um degrau abaixo do que está em volta, com borda.
pub fn well(r: egui::Rect, radius: u8, p: &Palette) -> egui::Shape {
    let fill = if p.dark {
        p.page.lerp_to_gamma(Color32::BLACK, 0.3)
    } else {
        p.highlight
    };
    egui::epaint::RectShape::new(
        r,
        CornerRadius::same(radius),
        fill,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    )
    .into()
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let stroke = |c| Stroke::new(1.0, c);
    v.panel_fill = p.page;
    v.window_fill = p.menu;
    v.extreme_bg_color = if p.dark { p.highlight } else { p.raised };
    v.faint_bg_color = p.sidebar;
    v.code_bg_color = p.code_bg;
    v.window_stroke = stroke(p.border);
    v.window_corner_radius = CornerRadius::same(RADIUS_XL);
    v.menu_corner_radius = CornerRadius::same(MENU_RADIUS);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = stroke(p.accent);
    v.hyperlink_color = p.accent;
    v.override_text_color = Some(p.ink);
    v.widgets.noninteractive.bg_stroke = stroke(p.border);
    v.widgets.noninteractive.fg_stroke = stroke(p.ink);
    // Contorno fino em campos de texto, caixas de escolha e bolinhas: atende contraste 3:1 (WCAG 1.4.11).
    for (w, weak, border) in [
        (
            &mut v.widgets.inactive,
            Color32::TRANSPARENT,
            p.control_border,
        ),
        (&mut v.widgets.hovered, p.hover, p.text3),
        (&mut v.widgets.active, p.highlight, p.text3),
    ] {
        w.corner_radius = CornerRadius::same(ROW_RADIUS);
        w.weak_bg_fill = weak;
        w.bg_fill = p.highlight;
        w.bg_stroke = stroke(border);
        w.fg_stroke = stroke(p.ink);
    }
    v.widgets.open.corner_radius = CornerRadius::same(ROW_RADIUS);
    v.widgets.open.weak_bg_fill = p.highlight;
    v.popup_shadow = shadow_float(p);
    v.window_shadow = shadow_modal(p);
    // Subpixel binning ativo para kerning regular do Inter em telas 1× e escalas fracionárias.
    v.text_options.subpixel_binning = true;
    ctx.set_visuals(v);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.menu_margin = egui::Margin::same(MENU_MARGIN);
    // Barras de rolagem finas e flutuantes: acompanham os degradês de rolagem sem pesar na tela.
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 6.0,
        handle_min_length: 24.0,
        bar_inner_margin: 2.0,
        bar_outer_margin: 2.0,
        floating_width: 6.0,
        floating_allocated_width: 0.0,
        foreground_color: false,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.15,
        interact_background_opacity: 0.25,
        dormant_handle_opacity: 0.22,
        active_handle_opacity: 0.45,
        interact_handle_opacity: 0.75,
        ..egui::style::ScrollStyle::floating()
    };
    // Dicas estreitas, que esperam um pouco menos e passam direto de um botão ao vizinho.
    style.spacing.tooltip_width = 280.0;
    style.interaction.tooltip_delay = 0.35;
    style.interaction.tooltip_grace_time = 0.4;
    // Texto sem tamanho explícito cai na escala do app (`FS_*`), não nos padrões do egui.
    for (kind, font) in [
        (egui::TextStyle::Body, egui::FontId::proportional(FS_UI)),
        (egui::TextStyle::Button, egui::FontId::proportional(FS_UI)),
        (egui::TextStyle::Small, egui::FontId::proportional(FS_SMALL)),
        (egui::TextStyle::Heading, medium(FS_PAGE)),
        (egui::TextStyle::Monospace, egui::FontId::monospace(MONO)),
    ] {
        style.text_styles.insert(kind, font);
    }
    style.animation_time = MOTION_MOVE;
    ctx.set_global_style(style);
}

/// Alinha `style.animation_time` do egui (usado por `CollapsingState` e widgets nativos) à
/// preferência "Reduzir animações", só reescrevendo quando o valor realmente muda.
pub fn sync_animation_time(ctx: &egui::Context, reduce: bool) {
    let want = if reduce { 0.0 } else { MOTION_MOVE };
    if (ctx.global_style().animation_time - want).abs() > f32::EPSILON {
        ctx.global_style_mut(|s| s.animation_time = want);
    }
}

/// Fontes que vão junto com o app (licença OFL/ISC, ver CREDITS.md): Inter em pesos fixos
/// (a fonte variável do sistema saía inclinada no egui), JetBrains Mono para código e um recorte
/// dos ícones Lucide. A fonte do sistema fica só como reserva para símbolos (⌘, ⇧…).
const INTER_400: &[u8] = include_bytes!("../assets/fonts/Inter-400.ttf");
const INTER_500: &[u8] = include_bytes!("../assets/fonts/Inter-500.ttf");
const INTER_600: &[u8] = include_bytes!("../assets/fonts/Inter-600.ttf");
const MONO_400: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-400.ttf");
const ICONS: &[u8] = include_bytes!("../assets/fonts/lucide-subset.ttf");

static FONT_MEDIUM: std::sync::LazyLock<FontFamily> =
    std::sync::LazyLock::new(|| FontFamily::Name("medium".into()));
static FONT_SEMIBOLD: std::sync::LazyLock<FontFamily> =
    std::sync::LazyLock::new(|| FontFamily::Name("semibold".into()));
static FONT_ICONS: std::sync::LazyLock<FontFamily> =
    std::sync::LazyLock::new(|| FontFamily::Name("icons".into()));

pub fn medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, FONT_MEDIUM.clone())
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FONT_SEMIBOLD.clone())
}

/// Letras que a interface mostra (ASCII, português acentuado e símbolos de uso frequente).
#[cfg(not(test))]
const WARM_CHARS: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~áàâãéêíóôõúüçÁÀÂÃÉÊÍÓÔÕÚÇ…·—–•✓×→←↑↓⌘⇧⌥⌃°ºª";

/// Os 14 tamanhos/pesos de texto mais usados na interface, distribuídos em 14 quadros para evitar
/// engasgos na primeira exibição de chat, títulos, diálogos e configurações.
fn warm_font(step: usize) -> Option<egui::FontId> {
    [
        egui::FontId::proportional(FS_UI),
        medium(FS_UI),
        egui::FontId::proportional(FS_SMALL),
        medium(FS_SMALL),
        egui::FontId::proportional(FS_CAPTION),
        egui::FontId::proportional(FS_READ),
        semibold(FS_READ),
        semibold(FS_TITLE),
        medium(FS_TITLE),
        medium(FS_PAGE),
        semibold(FS_PAGE),
        semibold(FS_H2),
        egui::FontId::monospace(MONO),
        egui::FontId::monospace(MONO_SMALL),
    ]
    .into_iter()
    .nth(step)
}

/// Número de passos de `warm_glyphs`.
pub const WARM_GLYPH_STEPS: usize = 14;

/// Rasteriza de antemão, um tamanho por chamada, os glifos que a interface vai usar: sem isso,
/// a primeira abertura de Configurações, paleta ou outra conversa paga a rasterização no meio
/// da animação. `step` conta de 0; devolve `true` enquanto restam passos.
pub fn warm_glyphs(ctx: &egui::Context, step: usize) -> bool {
    let Some(font) = warm_font(step) else {
        return false;
    };
    #[cfg(not(test))]
    ctx.fonts_mut(|f| {
        f.layout(
            WARM_CHARS.to_string(),
            font,
            Color32::PLACEHOLDER,
            f32::INFINITY,
        );
    });
    #[cfg(test)]
    let _ = (ctx, font);
    step + 1 < WARM_GLYPH_STEPS
}

pub fn icons(size: f32) -> egui::FontId {
    egui::FontId::new(size, FONT_ICONS.clone())
}

pub fn install_fonts(ctx: &egui::Context) {
    #[cfg(test)]
    {
        static CACHED: std::sync::OnceLock<FontDefinitions> = std::sync::OnceLock::new();
        ctx.set_fonts(CACHED.get_or_init(build_fonts).clone());
    }
    #[cfg(not(test))]
    ctx.set_fonts(build_fonts());
}

fn build_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        ("inter", INTER_400),
        ("inter-medium", INTER_500),
        ("inter-semibold", INTER_600),
        ("mono", MONO_400),
        ("icons", ICONS),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    #[cfg(not(test))]
    let symbols = std::fs::read("/System/Library/Fonts/SFNS.ttf")
        .ok()
        .map(|b| {
            fonts
                .font_data
                .insert("system-symbols".into(), Arc::new(FontData::from_owned(b)));
            "system-symbols".to_string()
        });
    #[cfg(test)]
    let symbols: Option<String> = None;
    let defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_defaults = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let chain = |first: &str| -> Vec<String> {
        // Ícones Lucide vivem apenas em U+E041..U+E4A3 (Private Use Area). Ficam antes da Inter
        // porque a Inter 4.1 também ocupa parte da PUA (ex.: U+E06D) com numerais alternativos.
        let mut v = vec!["icons".into(), first.to_string()];
        if first != "inter" {
            v.push("inter".into());
        }
        v.extend(symbols.clone());
        v.extend(defaults.iter().cloned());
        v
    };
    for (fam, first) in [
        (FontFamily::Proportional, "inter"),
        (FONT_MEDIUM.clone(), "inter-medium"),
        (FONT_SEMIBOLD.clone(), "inter-semibold"),
    ] {
        fonts.families.insert(fam, chain(first));
    }
    let mut mono = vec!["mono".to_string(), "inter".to_string()];
    mono.extend(symbols);
    mono.extend(mono_defaults);
    fonts.families.insert(FontFamily::Monospace, mono);
    fonts
        .families
        .insert(FONT_ICONS.clone(), vec!["icons".into()]);
    fonts
}

/// Escala de texto: seis tamanhos para o app inteiro.
pub const FS_CAPTION: f32 = 11.5;
pub const FS_SMALL: f32 = 12.5;
pub const FS_UI: f32 = 13.5;
pub const FS_READ: f32 = 14.5;
pub const FS_TITLE: f32 = 16.0;
pub const FS_H2: f32 = 17.5;
pub const FS_PAGE: f32 = 20.0;
/// Grade horizontal única da timeline (a partir da borda esquerda da coluna da conversa).
pub const TIMELINE_CHEVRON_X: f32 = 14.0;
pub const TIMELINE_TEXT_X: f32 = 28.0;
pub const TIMELINE_ICON_SIZE: f32 = 14.0;
/// Dois tamanhos de fonte fixa: código e metadados (caminhos, apelidos, durações).
pub const MONO: f32 = 12.5;
pub const MONO_SMALL: f32 = 11.5;
/// Espaço entre letras: textos pequenos abrem um pouco, títulos grandes fecham um pouco.
pub const TRACK_SMALL: f32 = 0.2;
pub const TRACK_PAGE: f32 = -0.2;
/// Entrelinha do texto secundário que quebra em linhas (descrições, detalhes de aviso).
pub const PROSE_LINE: f32 = 1.4;
/// Três durações (s) para o app inteiro: resposta ao mouse, algo que se move ou abre, e a
/// entrada de uma página (ou a troca de tema).
pub const MOTION_FAST: f32 = 0.12;
pub const MOTION_MOVE: f32 = 0.18;
pub const MOTION_PAGE: f32 = 0.24;

/// Ritmo vertical da timeline do chat (alinhado à escala `Density` do painel Swarm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatDensity {
    pub item_spacing_y: f32,
    pub turn_gap: f32,
    pub after_model: f32,
    pub after_narration: f32,
    pub after_work_closed: f32,
    pub after_work_open: f32,
    pub before_changes: f32,
    pub after_status: f32,
    pub after_card: f32,
    pub tool_row_h: f32,
    /// Ritmo do Markdown, somado ao `item_spacing_y`: entre blocos, entre o parágrafo que
    /// introduz uma lista e ela, entre itens de lista e a mais antes de um título.
    pub md_block_gap: f32,
    pub md_intro_list_gap: f32,
    pub md_list_gap: f32,
    pub md_heading_before: f32,
    pub line_height: f32,
}

pub const CHAT_COMFY: ChatDensity = ChatDensity {
    item_spacing_y: 6.0,
    turn_gap: 28.0,
    after_model: 4.0,
    after_narration: 4.0,
    after_work_closed: 12.0,
    after_work_open: 14.0,
    before_changes: 12.0,
    after_status: 4.0,
    after_card: 12.0,
    tool_row_h: ROW_DENSE,
    md_block_gap: 10.0,
    md_intro_list_gap: 2.0,
    md_list_gap: 6.0,
    md_heading_before: 10.0,
    line_height: 1.55,
};

pub const CHAT_COMPACT: ChatDensity = ChatDensity {
    item_spacing_y: 4.0,
    turn_gap: 18.0,
    after_model: 2.0,
    after_narration: 2.0,
    after_work_closed: 8.0,
    after_work_open: 10.0,
    before_changes: 8.0,
    after_status: 2.0,
    after_card: 8.0,
    tool_row_h: ROW_DENSE - SPACE_XXS,
    md_block_gap: 7.0,
    md_intro_list_gap: 1.0,
    md_list_gap: 4.0,
    md_heading_before: 6.0,
    line_height: 1.45,
};

/// Papel visual de uma superfície adaptativa sobre papel de parede/shader (`rich_bg`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    Card,
    StickyBar,
    Quote,
    CodeBlock,
    InlineCode,
    Composer,
}

#[derive(Clone, Copy, Debug)]
pub struct SurfaceStyle {
    pub fill: Color32,
    pub stroke: Color32,
}

/// Calcula preenchimento e borda consistentes para cards, citações, blocos de código e barras
/// sobre fundo simples ou backdrop rico (`rich_bg`), preservando contraste em claro e escuro.
pub fn adaptive_surface(
    p: &Palette,
    role: SurfaceRole,
    rich_bg: bool,
    tint: Option<Color32>,
) -> SurfaceStyle {
    match role {
        SurfaceRole::Card => {
            let alpha = if rich_bg {
                if p.dark { 0.86 } else { 0.90 }
            } else {
                if p.dark { 0.92 } else { 0.82 }
            };
            let base = p.surface.gamma_multiply(alpha);
            let fill = tint.map_or(base, |c| {
                base.lerp_to_gamma(c, if p.dark { 0.035 } else { 0.025 })
            });
            let border = if rich_bg {
                p.border_strong
                    .gamma_multiply(if p.dark { 0.55 } else { 0.45 })
            } else {
                p.border
            };
            let stroke = tint.map_or(border, |c| border.lerp_to_gamma(c, 0.25));
            SurfaceStyle { fill, stroke }
        }
        SurfaceRole::StickyBar => SurfaceStyle {
            fill: p.page.gamma_multiply(if rich_bg { 0.88 } else { 1.0 }),
            stroke: p.border,
        },
        SurfaceRole::Quote => match tint {
            Some(accent) => {
                let base = if rich_bg {
                    p.surface.gamma_multiply(if p.dark { 0.86 } else { 0.90 })
                } else {
                    p.page
                };
                SurfaceStyle {
                    fill: base.lerp_to_gamma(accent, if p.dark { 0.09 } else { 0.06 }),
                    stroke: accent.gamma_multiply(if rich_bg { 0.34 } else { 0.24 }),
                }
            }
            None => {
                let fill = if rich_bg {
                    p.surface.gamma_multiply(if p.dark { 0.86 } else { 0.90 })
                } else {
                    p.surface
                };
                let stroke = p.border.gamma_multiply(if rich_bg { 0.95 } else { 0.65 });
                SurfaceStyle { fill, stroke }
            }
        },
        SurfaceRole::CodeBlock => {
            let alpha = if rich_bg {
                if p.dark { 0.88 } else { 0.92 }
            } else {
                1.0
            };
            SurfaceStyle {
                fill: p.code_bg.gamma_multiply(alpha),
                stroke: if rich_bg {
                    p.border_strong
                        .gamma_multiply(if p.dark { 0.55 } else { 0.45 })
                } else {
                    p.border
                },
            }
        }
        SurfaceRole::InlineCode => {
            let fill = if p.dark {
                p.surface.lerp_to_gamma(p.raised, 0.48)
            } else {
                p.code_bg
                    .lerp_to_gamma(p.border, if rich_bg { 0.14 } else { 0.04 })
            };
            let stroke = p.border.gamma_multiply(if rich_bg { 1.0 } else { 0.85 });
            SurfaceStyle { fill, stroke }
        }
        SurfaceRole::Composer => {
            let alpha = if rich_bg { 0.95 } else { 1.0 };
            SurfaceStyle {
                fill: p.raised.gamma_multiply(alpha),
                stroke: if rich_bg {
                    p.border.lerp_to_gamma(p.border_strong, 0.35)
                } else {
                    p.border
                },
            }
        }
    }
}

/// Cores do contêiner unificado `composer_tray`: `(composer_fill, dock_fill, idle_border)`.
pub fn composer_surfaces(p: &Palette, rich_bg: bool) -> (Color32, Color32, Color32) {
    let comp = adaptive_surface(p, SurfaceRole::Composer, rich_bg, None);
    let dock_fill = if rich_bg {
        p.surface.gamma_multiply(if p.dark { 0.86 } else { 0.90 })
    } else {
        p.surface
    };
    (comp.fill, dock_fill, comp.stroke)
}

pub fn chat_density(compact: bool) -> ChatDensity {
    if compact { CHAT_COMPACT } else { CHAT_COMFY }
}

const _: () = {
    assert!(!LIGHT.dark && DARK.dark);
    assert!(SIDEBAR_MIN <= SIDEBAR_WIDTH);
    assert!(SIDEBAR_WIDTH <= SIDEBAR_MAX);
    assert!(PANEL_MIN <= PANEL_WIDTH);
    assert!(PROSE_MAX <= TRANSCRIPT_MAX);
    assert!(BUTTON_RADIUS == RADIUS_M);
    assert!(MENU_RADIUS == RADIUS_L);
    assert!(COMPOSER_RADIUS == RADIUS_XL);
    assert!(ROW_RADIUS == RADIUS_M);
    assert!(CARD_RADIUS == RADIUS_L);
    assert!(!INTER_400.is_empty());
    assert!(!INTER_500.is_empty());
    assert!(!INTER_600.is_empty());
    assert!(!MONO_400.is_empty());
    assert!(!ICONS.is_empty());
};

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(c: Color32) -> f32 {
        0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
    }

    #[test]
    fn palettes_have_strong_ink_contrast() {
        assert!(luma(LIGHT.page) > luma(LIGHT.ink) + 180.0);
        assert!(luma(DARK.ink) > luma(DARK.page) + 180.0);
        assert!(luma(strong_ink(&LIGHT)) <= luma(LIGHT.ink));
        assert!(luma(strong_ink(&DARK)) >= luma(DARK.ink));
    }

    #[test]
    fn bundled_fonts_are_installed() {
        let defs = build_fonts();
        assert!(defs.font_data.contains_key("inter"));
        assert!(defs.font_data.contains_key("mono"));
        assert!(defs.font_data.contains_key("icons"));
    }

    fn rel_luminance(c: Color32) -> f32 {
        let lin = |u: u8| {
            let s = f32::from(u) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn over_srgb(fg: Color32, bg: Color32) -> Color32 {
        // `Color32` do egui já armazena canais pré-multiplicados em sRGB.
        let a = f32::from(fg.a()) / 255.0;
        let ch = |f: u8, b: u8| {
            (f32::from(f) + f32::from(b) * (1.0 - a))
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
    }

    fn contrast_ratio(fg: Color32, bg: Color32) -> f32 {
        let solid_fg = over_srgb(fg, bg);
        let l1 = rel_luminance(solid_fg);
        let l2 = rel_luminance(bg);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn adaptive_surface_preserves_contrast_and_rich_alpha() {
        let dark_bgs = [
            DARK.page,
            Color32::from_rgb(0x0b, 0x28, 0x2c),
            Color32::from_rgb(0x11, 0x6c, 0x7e),
            Color32::from_rgb(0x43, 0x6e, 0x95),
        ];
        let light_bgs = [LIGHT.page, Color32::from_rgb(0xa0, 0xe5, 0xf3)];
        for pal in [&LIGHT, &DARK] {
            let bgs: &[Color32] = if pal.dark { &dark_bgs } else { &light_bgs };
            for role in [
                SurfaceRole::Card,
                SurfaceRole::StickyBar,
                SurfaceRole::Quote,
                SurfaceRole::CodeBlock,
                SurfaceRole::InlineCode,
                SurfaceRole::Composer,
            ] {
                let plain = adaptive_surface(pal, role, false, None);
                let rich = adaptive_surface(pal, role, true, None);
                assert!(plain.fill.a() > 0 && rich.fill.a() > 0);
                assert!(plain.stroke.a() > 0 && rich.stroke.a() > 0);
                if role != SurfaceRole::InlineCode {
                    for &bg in bgs {
                        let surface_bg = over_srgb(rich.fill, bg);
                        for (name, fg) in [
                            ("ink", pal.ink),
                            ("text2", pal.text2),
                            ("text3", pal.text3),
                            ("danger", pal.danger),
                        ] {
                            let ratio = contrast_ratio(fg, surface_bg);
                            assert!(
                                ratio >= 4.5,
                                "WCAG AA < 4.5 ({ratio:.2}) para dark={} role={role:?} fg={name}",
                                pal.dark
                            );
                        }
                    }
                }
            }
            let (comp_fill, dock_fill, comp_border) = composer_surfaces(pal, true);
            assert!(comp_border.a() > 0);
            for &bg in bgs {
                assert!(contrast_ratio(pal.text3, over_srgb(comp_fill, bg)) >= 4.5);
                assert!(contrast_ratio(pal.text3, over_srgb(dock_fill, bg)) >= 4.5);
            }
            let tinted = adaptive_surface(pal, SurfaceRole::Card, true, Some(pal.danger));
            let base = adaptive_surface(pal, SurfaceRole::Card, true, None);
            assert_ne!(tinted.fill, base.fill);
        }
        let light_inline_plain = adaptive_surface(&LIGHT, SurfaceRole::InlineCode, false, None);
        let light_inline_rich = adaptive_surface(&LIGHT, SurfaceRole::InlineCode, true, None);
        assert!(luma(light_inline_rich.fill) <= luma(light_inline_plain.fill));
    }

    #[test]
    fn wcag_control_border_syntax_and_disabled_contrast() {
        for pal in [&LIGHT, &DARK] {
            for (bg_name, bg) in [
                ("page", pal.page),
                ("surface", pal.surface),
                ("raised", pal.raised),
            ] {
                let ratio = contrast_ratio(pal.control_border, bg);
                assert!(
                    ratio >= 3.0,
                    "control_border < 3.0 ({ratio:.2}) para dark={} bg={bg_name}",
                    pal.dark
                );
            }
            let sb_ratio = contrast_ratio(pal.text3, pal.sidebar);
            assert!(
                sb_ratio >= 4.5,
                "text3 sobre sidebar < 4.5 ({sb_ratio:.2}) para dark={}",
                pal.dark
            );
        }
        for (tok_name, fg) in [
            ("keyword", SYNTAX_LIGHT.keyword),
            ("string", SYNTAX_LIGHT.string),
            ("number", SYNTAX_LIGHT.number),
            ("ty", SYNTAX_LIGHT.ty),
            ("func", SYNTAX_LIGHT.func),
        ] {
            let ratio = contrast_ratio(fg, LIGHT.code_bg);
            assert!(
                ratio >= 4.5,
                "SYNTAX_LIGHT.{tok_name} < 4.5 ({ratio:.2}) sobre LIGHT.code_bg"
            );
        }
    }
}
