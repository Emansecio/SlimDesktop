use crate::app::*;
/// centro de `r`. "■" (parar) é desenhado como quadrado cheio.
pub(in crate::app) fn paint_glyph(painter: &egui::Painter, r: egui::Rect, glyph: &str, c: Color32) {
    let size = (r.width().min(r.height()) * 0.66).clamp(14.0, 16.5);
    // Os desenhos que a fonte de ícones não tem (ou que são vetoriais próprios, como o Swarm).
    if is_vector_icon(glyph) {
        paint_icon(painter, r.center(), glyph, size, c);
        return;
    }
    if glyph == "■" {
        let q = egui::Rect::from_center_size(r.center(), Vec2::splat(size * 0.6));
        painter.rect_filled(q, CornerRadius::same(theme::RADIUS_XXS), c);
        return;
    }
    // Mencionar (@arquivo): o próprio caractere, no tamanho do ícone.
    if glyph == "@" {
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "@",
            FontId::proportional(size),
            c,
        );
        return;
    }
    let Some(ch) = lucide(glyph) else {
        painter.circle_filled(r.center(), 2.0, c);
        return;
    };
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        theme::icons(size),
        c,
    );
}

/// Os ícones que o `paint_icon` desenha em vetor, por não estarem na fonte.
pub(in crate::app) fn is_vector_icon(glyph: &str) -> bool {
    matches!(
        glyph,
        "dot-ring" | "lock-open" | "code" | "image" | "keyboard" | "swarm" | "−" | "↓" | "↩"
    )
}

/// Ícone Lucide num tamanho exato, centrado em `c` (o `paint_glyph` escolhe o tamanho pela caixa).
pub(crate) fn paint_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    glyph: &str,
    size: f32,
    color: Color32,
) {
    // Desenhos que a fonte de ícones não tem: o anel com ponto (não lida), o cadeado aberto, `</>`, etc.
    if is_vector_icon(glyph) {
        let u = size / 24.0;
        let at = |x: f32, y: f32| c + Vec2::new((x - 12.0) * u, (y - 12.0) * u);
        let stroke = Stroke::new((2.0 * u).max(1.1), color);
        let box_rad = CornerRadius::same((2.0 * u).round() as u8);
        let line = |pts: Vec<egui::Pos2>, st: Stroke| {
            painter.add(egui::Shape::line(pts, st));
        };
        match glyph {
            "dot-ring" => {
                painter.circle_stroke(c, size * 0.36, Stroke::new(1.3, color));
                painter.circle_filled(c, size * 0.14, color);
            }
            // O "lock-open" do Lucide (grade de 24, traço 2): a caixa e a haste aberta à direita.
            "lock-open" => {
                painter.rect_stroke(
                    egui::Rect::from_min_max(at(3.0, 11.0), at(21.0, 22.0)),
                    box_rad,
                    stroke,
                    egui::StrokeKind::Middle,
                );
                let (from, to) = (
                    std::f32::consts::PI,
                    (-1.0f32).atan2(4.9) + std::f32::consts::TAU,
                );
                let mut pts = vec![at(7.0, 11.0)];
                pts.extend(
                    (0..=16)
                        .map(|k| from + (to - from) * k as f32 / 16.0)
                        .map(|a| at(12.0 + 5.0 * a.cos(), 7.0 + 5.0 * a.sin())),
                );
                line(pts, stroke);
            }
            // O "code" do Lucide (grade de 24, traço 2): `<` de (8,6) a (8,18) e `>` de (16,6) a (16,18).
            "code" => {
                line(vec![at(8.0, 6.0), at(2.0, 12.0), at(8.0, 18.0)], stroke);
                line(vec![at(16.0, 6.0), at(22.0, 12.0), at(16.0, 18.0)], stroke);
            }
            // O "image" do Lucide (grade de 24, traço 2): a moldura, o sol e a encosta.
            "image" => {
                painter.rect_stroke(
                    egui::Rect::from_min_max(at(3.0, 3.0), at(21.0, 21.0)),
                    box_rad,
                    stroke,
                    egui::StrokeKind::Middle,
                );
                painter.circle_stroke(at(9.0, 9.0), 2.0 * u, stroke);
                line(vec![at(21.0, 15.0), at(16.0, 10.0), at(5.0, 21.0)], stroke);
            }
            // O "keyboard" do Lucide (grade de 24, traço 2): a caixa, duas fileiras de teclas e a barra.
            "keyboard" => {
                painter.rect_stroke(
                    egui::Rect::from_min_max(at(2.0, 4.0), at(22.0, 20.0)),
                    box_rad,
                    stroke,
                    egui::StrokeKind::Middle,
                );
                for (x, y) in [
                    (6.0, 8.0),
                    (10.0, 8.0),
                    (14.0, 8.0),
                    (18.0, 8.0),
                    (8.0, 12.0),
                    (12.0, 12.0),
                    (16.0, 12.0),
                ] {
                    painter.circle_filled(at(x, y), stroke.width * 0.5, color);
                }
                painter.line_segment([at(7.0, 16.0), at(17.0, 16.0)], stroke);
            }
            // Ícone vetorial do Swarm (grade de 24, traço fino Lucide): constelação/grafo de 3 nós conectados.
            "swarm" => {
                let sw = (1.85 * u).max(1.1);
                let st = Stroke::new(sw, color);
                let (n0, n1, n2) = (at(12.0, 5.2), at(5.2, 18.2), at(18.8, 18.2));
                let (r0, r1) = (2.8 * u, 2.5 * u);
                let edge = |a: egui::Pos2, ra: f32, b: egui::Pos2, rb: f32| {
                    let d = b - a;
                    let dir = d / d.length().max(1e-3);
                    painter
                        .line_segment([a + dir * (ra + sw * 0.15), b - dir * (rb + sw * 0.15)], st);
                };
                edge(n0, r0, n1, r1);
                edge(n0, r0, n2, r1);
                edge(n1, r1, n2, r1);
                painter.circle_stroke(n0, r0, st);
                painter.circle_filled(n0, (1.0 * u).max(0.8), color);
                painter.circle_stroke(n1, r1, st);
                painter.circle_stroke(n2, r1, st);
            }
            "−" => line(vec![at(5.0, 12.0), at(19.0, 12.0)], stroke),
            "↓" => {
                line(vec![at(12.0, 5.0), at(12.0, 19.0)], stroke);
                line(vec![at(5.0, 12.0), at(12.0, 19.0), at(19.0, 12.0)], stroke);
            }
            // "↩": ponta em (4,9), haste até (14.5, 9), meia-volta (r=5.5, centro 14.5,14.5) e fim em (11,20).
            _ => {
                line(vec![at(9.0, 14.0), at(4.0, 9.0), at(9.0, 4.0)], stroke);
                let mut pts = vec![at(4.0, 9.0)];
                pts.extend(
                    (0..=16)
                        .map(|k| std::f32::consts::PI * (k as f32 / 16.0 - 0.5))
                        .map(|a| at(14.5 + 5.5 * a.cos(), 14.5 + 5.5 * a.sin())),
                );
                pts.push(at(11.0, 20.0));
                line(pts, stroke);
            }
        }
        return;
    }
    if let Some(ch) = lucide(glyph) {
        painter.text(
            c,
            egui::Align2::CENTER_CENTER,
            ch,
            theme::icons(size),
            color,
        );
    }
}

/// O ícone como caractere, para pôr no meio de um texto (a fonte de ícones é reserva das outras).
pub(in crate::app) fn ic(glyph: &str) -> char {
    lucide(glyph).unwrap_or('•')
}

/// Código do ícone Lucide (lucide-static 1.72) para cada nome curto usado na interface.
pub(in crate::app) fn lucide(glyph: &str) -> Option<char> {
    let code = match glyph {
        "＋" | "+" => 0xe13d, // plus
        "✎" => 0xe172,        // square-pen (nova sessão)
        "⌕" => 0xe151,        // search
        "⚙" => 0xe154,        // settings
        "☀" => 0xe178,        // sun
        "☾" => 0xe11e,        // moon
        "◐" => 0xe2b2,        // sun-moon (tema do sistema)
        "⏱" => 0xe087,        // clock (mais recentes)
        "⋯" => 0xe0b6,        // ellipsis
        "▯" => 0xe12a,        // panel-left (sidebar)
        "◫" => 0xe431,        // panel-right (painel do projeto)
        "▣" => 0xe0d9,        // folder-plus (novo projeto)
        "💻" => 0xe1cd,       // laptop (sessão local)
        "⌄" => 0xe06d,        // chevron-down
        "⌃" => 0xe070,        // chevron-up
        "›" => 0xe06f,        // chevron-right
        "📄" => 0xe0cc,       // file-text
        "✏" => 0xe1f9,        // pencil
        ">_" => 0xe20a,       // square-terminal
        "🌐" => 0xe0e8,       // globe
        "◇" => 0xe1bb,        // bot (agentes)
        "☑" => 0xe1d0,        // list-checks
        "•" => 0xe44f,        // dot
        "ⓘ" => 0xe0f9,        // info
        "☰" => 0xe106,        // list (ordem manual)
        "A–Z" => 0xe415,      // arrow-down-a-z
        "↑" => 0xe04a,        // arrow-up (enviar)
        "📁" => 0xe0d7,       // folder
        "📂" => 0xe247,       // folder-open
        "⇄" => 0xe359,        // git-compare
        "↻" => 0xe145,        // refresh-cw
        "✕" => 0xe1b2,        // x
        "✓" => 0xe06c,        // check
        "←" => 0xe048,        // arrow-left
        "📌" => 0xe259,       // pin
        "🗄" => 0xe041,        // archive
        "🗑" => 0xe18e,        // trash-2
        "↗" => 0xe0b9,        // external-link
        "📎" => 0xe12d,       // paperclip
        "⧉" => 0xe09e,        // copy
        "⚌" => 0xe29a,        // sliders-horizontal
        "eye" => 0xe0ba,      // eye (read-only)
        "ok" => 0xe226,       // circle-check
        "fail" => 0xe084,     // circle-x
        "alert" => 0xe077,    // circle-alert
        "key" => 0xe4a3,      // key-round
        "spark" => 0xe412,    // sparkles
        "updown" => 0xe211,   // chevrons-up-down
        "cpu" => 0xe0a9,      // cpu (modelo)
        "plug" => 0xe37f,     // plug
        "repo" => 0xe40a,     // folder-git-2
        _ => return None,
    };
    char::from_u32(code)
}

/// Nó de acessibilidade que o leitor de tela anuncia quando aparece (região "polite"), para
/// Barrinhas de nível: largura, vão entre elas e vão até o texto.
pub(in crate::app) const BAR_W: f32 = 2.0;
pub(in crate::app) const BAR_STEP: f32 = 3.5;
pub(in crate::app) const BARS_GAP: f32 = 8.0;

pub(in crate::app) fn bars_w(n: usize) -> f32 {
    n as f32 * BAR_STEP - (BAR_STEP - BAR_W)
}

/// `n` barrinhas crescentes (de 4 a 11 px), as `lit` primeiras acesas; `left_center` é o meio da
/// borda esquerda.
pub(in crate::app) fn paint_bars(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    lit: usize,
    n: usize,
    on: Color32,
    off: Color32,
) {
    let base = left_center.y + 5.5;
    for i in 0..n {
        let h = 4.0
            + 7.0
                * if n > 1 {
                    i as f32 / (n - 1) as f32
                } else {
                    1.0
                };
        let x = left_center.x + i as f32 * BAR_STEP;
        let r = egui::Rect::from_min_max(egui::pos2(x, base - h), egui::pos2(x + BAR_W, base));
        painter.rect_filled(
            r,
            CornerRadius::same(theme::RADIUS_XXS),
            if i < lit { on } else { off },
        );
    }
}

/// Seta dos chips: largura e vão até o texto.
pub(in crate::app) const CHEVRON_W: f32 = 8.0;
pub(in crate::app) const CHEVRON_GAP: f32 = 6.0;

/// Seta "⌄" que vira "⌃" conforme `up` vai de 0 a 1 (menu do chip aberto).
pub(in crate::app) fn paint_flip_chevron(
    painter: &egui::Painter,
    c: egui::Pos2,
    up: f32,
    color: Color32,
) {
    let dy = 1.6 * (1.0 - 2.0 * up.clamp(0.0, 1.0));
    let pts = vec![
        c + Vec2::new(-3.6, -dy),
        c + Vec2::new(0.0, dy),
        c + Vec2::new(3.6, -dy),
    ];
    painter.add(egui::Shape::line(pts, Stroke::new(1.4, color)));
}

/// Marca do agente: o anel do app para o Slim; o losango para o agente de teste e para o que
/// sobrou de um programa antigo.
pub(in crate::app) fn paint_agent_mark(
    painter: &egui::Painter,
    r: egui::Rect,
    kind: AgentKind,
    color: Color32,
) {
    if kind == AgentKind::Slim {
        paint_logo(painter, r.center(), r.width() * 0.5, color);
    } else {
        paint_glyph(painter, r.expand(3.0), "◇", color);
    }
}

/// Seta "›" que gira até "⌄" conforme `open` vai de 0 a 1 (mesmo desenho do chevron Lucide a 14 px).
pub(in crate::app) fn paint_chevron(
    painter: &egui::Painter,
    c: egui::Pos2,
    open: f32,
    color: Color32,
) {
    painter.line(chevron_points(c, open).to_vec(), Stroke::new(1.3, color));
}

pub(in crate::app) fn chevron_points(c: egui::Pos2, open: f32) -> [egui::Pos2; 3] {
    let rot = egui::emath::Rot2::from_angle(open.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2);
    [
        Vec2::new(-1.75, -3.5),
        Vec2::new(1.75, 0.0),
        Vec2::new(-1.75, 3.5),
    ]
    .map(|v| c + rot * v)
}
