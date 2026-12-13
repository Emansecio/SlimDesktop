//! Polimento da linha do tempo da conversa:
//! 1. Detecção e limpeza de frases curtas de introdução ("Vou verificar...", "Let me run...")
//!    antes de chamadas de ferramenta, para fundi-las ao cabeçalho do bloco de passos.
//! 2. Cabeçalho fixo (sticky) no topo da área visível enquanto um bloco de passos longo rola.

use super::*;
use eframe::egui::{LayerId, Order, Rangef, Rect, pos2};

const MAX_LEAD_IN_CHARS: usize = 140;

/// Prefixos conversacionais removidos por `lead_in_title` (mais longos primeiro).
const STRIP_OPENERS: &[&str] = &[
    // Português
    "primeiro, vou ",
    "primeiro vou ",
    "agora, vou ",
    "agora vou ",
    "em seguida, vou ",
    "em seguida vou ",
    "então, vou ",
    "então vou ",
    "certo, vou ",
    "ok, vou ",
    "deixa eu ",
    "deixe-me ",
    "deixe me ",
    "vou apenas ",
    "vou só ",
    "vou ",
    "vamos ",
    // Inglês
    "first, i'm going to ",
    "first i'm going to ",
    "first, let me ",
    "first let me ",
    "first, i will ",
    "first i will ",
    "first, i'll ",
    "first i'll ",
    "now, i'm going to ",
    "now i'm going to ",
    "now, let me ",
    "now let me ",
    "now, i will ",
    "now i will ",
    "now, i'll ",
    "now i'll ",
    "next, let me ",
    "next let me ",
    "next, i will ",
    "next i will ",
    "next, i'll ",
    "next i'll ",
    "okay, let me ",
    "ok, let me ",
    "sure, let me ",
    "let me just ",
    "let me ",
    "i'm going to ",
    "i am going to ",
    "i will just ",
    "i will ",
    "i'll just ",
    "i'll ",
    "let's ",
];

/// Gerúndios que anunciam uma ação imediata (mantidos no título limpo).
const GERUND_OPENERS: &[&str] = &[
    // Português
    "verificando ",
    "lendo ",
    "buscando ",
    "checando ",
    "inspecionando ",
    "analisando ",
    "rodando ",
    "executando ",
    "procurando ",
    "abrindo ",
    "investigando ",
    "testando ",
    "conferindo ",
    "examinando ",
    // Inglês
    "checking ",
    "looking at ",
    "looking into ",
    "looking for ",
    "reading ",
    "searching ",
    "inspecting ",
    "running ",
    "opening ",
    "examining ",
    "investigating ",
    "testing ",
    "exploring ",
    "verifying ",
];

/// Expressões que indicam achado, relato ou ressalva substantiva — nunca devem ser dobradas.
const SUBSTANTIVE_MARKERS: &[&str] = &[
    "note que",
    "percebi",
    "encontrei",
    "descobri",
    "vi que",
    "vejo que",
    "reparei",
    "constatei",
    "porém",
    "no entanto",
    "na verdade",
    "i should note",
    "note that",
    "i noticed",
    "i found",
    "i discovered",
    "i see that",
    "turns out",
    "however,",
];

/// Palavras que, após vírgula num gerúndio ("Looking at X, Y fails"), denunciam uma constatação.
const GERUND_FINDING_WORDS: &[&str] = &[
    "fails", "failed", "fail", "broken", "is", "are", "was", "were", "has", "have", "doesn't",
    "don't", "can't", "won't", "shows", "seems", "looks", "está", "estão", "tem", "não", "falha",
    "falhou", "parece", "mostra", "há",
];

fn normalize_for_match(s: &str) -> String {
    s.replace('’', "'").to_lowercase()
}

fn has_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .any(|tok| tok == word)
}

fn match_opener(low: &str) -> Option<(usize, &str, bool)> {
    if let Some(p) = STRIP_OPENERS.iter().copied().find(|p| low.starts_with(p)) {
        return Some((p.chars().count(), &low[p.len()..], false));
    }
    let rest = low.strip_prefix("estou ").unwrap_or(low);
    let p = GERUND_OPENERS
        .iter()
        .copied()
        .find(|p| rest.starts_with(p))?;
    let skip = if low.starts_with("estou ") {
        "estou ".chars().count()
    } else {
        0
    };
    Some((skip, &rest[p.len()..], true))
}

/// Detecta frases curtas de 1 linha anunciando o próximo passo (PT/EN) antes de chamadas de
/// ferramenta, excluindo perguntas e relatos/achados substantivos.
pub(super) fn is_lead_in(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.chars().count() > MAX_LEAD_IN_CHARS
        || trimmed.ends_with('?')
        || ["#", ">", "- ", "* ", "```"]
            .iter()
            .any(|p| trimmed.starts_with(p))
        || trimmed.contains(". ")
        || trimmed.contains("! ")
    {
        return false;
    }
    let low = normalize_for_match(trimmed);
    if SUBSTANTIVE_MARKERS.iter().any(|m| low.contains(m)) {
        return false;
    }
    let Some((_, tail, is_gerund)) = match_opener(&low) else {
        return false;
    };
    let rest = tail.trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ':' | '…'));
    if rest.is_empty() {
        return false;
    }
    // "Looking at X, Y fails" tem uma constatação após a vírgula — não é simples anúncio.
    !is_gerund
        || rest
            .split_once(',')
            .is_none_or(|(_, after)| !GERUND_FINDING_WORDS.iter().any(|w| has_word(after, w)))
}

fn strip_inline_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("**") || rest.starts_with("__") {
            i += 2;
            continue;
        }
        if rest.starts_with('[')
            && let Some(mid) = rest[1..].find("](")
            && let Some(end) = rest[1 + mid + 2..].find(')')
        {
            out.push_str(&rest[1..1 + mid]);
            i += 1 + mid + 2 + end + 1;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        if ch != '`' {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out
}

/// Limpa uma frase de introdução removendo o abridor conversacional, sintaxe Markdown inline,
/// aplicando maiúscula apenas na primeira letra e retirando pontuação final (`.`, `:`, `…`).
pub(super) fn lead_in_title(text: &str) -> String {
    let trimmed = text.trim();
    let low = normalize_for_match(trimmed);
    let body = match match_opener(&low) {
        Some((skip, _, _)) if skip > 0 => {
            let idx = trimmed
                .char_indices()
                .nth(skip)
                .map_or(trimmed.len(), |(i, _)| i);
            trimmed[idx..].trim_start()
        }
        _ => trimmed,
    };
    let clean = strip_inline_md(
        body.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ':' | '…')),
    );
    let mut chars = clean.trim().chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    format!("{}{}", first.to_uppercase(), chars.as_str())
}

/// Indica se o cabeçalho do bloco de passos deve ficar fixo no topo da área visível.
pub(super) fn should_stick_work_header(
    clip_top: f32,
    header_top: f32,
    header_h: f32,
    body_bottom: f32,
    open_f: f32,
) -> bool {
    open_f > 0.05 && header_top < clip_top && body_bottom > clip_top + header_h + 10.0
}

/// Metadados extras opcionais exibidos no cabeçalho fixo (arquivo principal e jobs em 2º plano).
#[derive(Clone, Copy, Default)]
pub(super) struct StickyExtra<'a> {
    pub(super) main_file: Option<&'a str>,
    pub(super) bg_pill: Option<(&'a str, Option<Color32>)>,
}

/// Pinta um cabeçalho fixo no topo de `clip_rect` quando o cabeçalho real de um `work_group`
/// aberto já rolou para fora da tela mas o corpo ainda continua visível. Devolve `true` se
/// clicado (para recolher o bloco).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_sticky_work_header(
    ui: &mut Ui,
    p: &Palette,
    clip_rect: Rect,
    header_rect: Rect,
    body_bottom: f32,
    col_x_range: Rangef,
    title: &str,
    fail_label: Option<&str>,
    fail_color: Color32,
    active: bool,
    open_f: f32,
    rich_bg: bool,
    extras: StickyExtra<'_>,
    id: Id,
) -> bool {
    if !should_stick_work_header(
        clip_rect.top(),
        header_rect.top(),
        header_rect.height(),
        body_bottom,
        open_f,
    ) {
        return false;
    }
    let reduced = motion(ui.ctx(), 1.0) <= 0.0;
    let bar_h = (header_rect.height() + 4.0).max(26.0);
    let in_t = if reduced {
        1.0
    } else {
        egui::emath::easing::cubic_out(
            ((clip_rect.top() - header_rect.top()) / 14.0).clamp(0.0, 1.0),
        )
    };
    let push_y = (body_bottom - (clip_rect.top() + bar_h + 10.0)).min(0.0);
    let out_t = ((body_bottom - clip_rect.top() - 10.0) / bar_h).clamp(0.0, 1.0);
    let alpha = (in_t * out_t).clamp(0.0, 1.0);
    let slide_y = push_y - if reduced { 0.0 } else { (1.0 - in_t) * 5.0 };
    let bar_rect = Rect::from_min_max(
        pos2(col_x_range.min, clip_rect.top() + slide_y),
        pos2(col_x_range.max, clip_rect.top() + bar_h + slide_y),
    );
    let sticky_id = id.with("sticky");
    let resp = ui.interact(bar_rect.intersect(clip_rect), sticky_id, Sense::click());
    ax_sel(&resp, true, title);
    let h = hover_anim(ui, &resp);
    let painter = ui
        .ctx()
        .layer_painter(LayerId::new(Order::Middle, sticky_id.with("layer")))
        .with_clip_rect(clip_rect);
    let sticky_style = theme::adaptive_surface(p, theme::SurfaceRole::StickyBar, rich_bg, None);
    painter.rect_filled(
        bar_rect,
        CornerRadius::ZERO,
        sticky_style.fill.gamma_multiply(alpha),
    );
    if h > 0.01 {
        rect_fill(
            &painter,
            bar_rect.shrink2(Vec2::new(0.0, 2.0)),
            theme::ROW_RADIUS,
            p.hover.gamma_multiply(h * alpha),
        );
    }
    focus_ring(
        ui,
        &resp,
        bar_rect.intersect(clip_rect),
        theme::ROW_RADIUS,
        p,
    );
    paint_fade(
        &painter,
        Rect::from_min_max(
            pos2(bar_rect.left(), bar_rect.bottom()),
            pos2(bar_rect.right(), bar_rect.bottom() + 6.0),
        ),
        Color32::from_black_alpha(if p.dark { 36 } else { 14 }).gamma_multiply(alpha),
        true,
    );
    painter.hline(
        bar_rect.x_range(),
        bar_rect.bottom(),
        Stroke::new(1.0, p.border.gamma_multiply(alpha)),
    );
    let cy = bar_rect.center().y;
    paint_chevron(
        &painter,
        pos2(bar_rect.left() + theme::TIMELINE_CHEVRON_X, cy),
        open_f,
        p.text3.lerp_to_gamma(p.ink, h).gamma_multiply(alpha),
    );
    let font = FontId::proportional(theme::FS_UI);
    let fail_pill = fail_label.filter(|s| !s.is_empty()).map(|s| {
        let label = s.trim_start_matches(" · ");
        measure_status_pill(
            &painter,
            label,
            FontId::proportional(theme::FS_CAPTION),
            fail_color,
        )
    });
    let bg_pill = extras.bg_pill.map(|(lbl, tint)| {
        let fg = tint.unwrap_or(p.text2);
        let measured =
            measure_status_pill(&painter, lbl, FontId::proportional(theme::FS_CAPTION), fg);
        (measured, fg, tint)
    });
    let title_w = if active {
        tabular_width(&painter, title, &font)
    } else {
        plain_width(&painter, title, font.clone())
    };
    let text_start = bar_rect.left() + theme::TIMELINE_TEXT_X;
    let pulse_reserve = if active { 18.0 } else { 0.0 };
    let mut right_edge = bar_rect.right() - 10.0;
    if let Some((fg_g, fg_sz)) = fail_pill {
        let px = right_edge - fg_sz.x;
        if px >= text_start + 36.0 + pulse_reserve {
            paint_status_pill(
                &painter,
                p,
                pos2(px, cy),
                (fg_g, fg_sz),
                fail_color,
                Some(fail_color),
                alpha,
            );
            right_edge = px - 6.0;
        }
    }
    if let Some(((bg_g, bg_sz), bg_fg, bg_tint)) = bg_pill {
        let px = right_edge - bg_sz.x;
        if px >= text_start + title_w + pulse_reserve + 10.0 {
            paint_status_pill(
                &painter,
                p,
                pos2(px, cy),
                (bg_g, bg_sz),
                bg_fg,
                bg_tint,
                alpha,
            );
            right_edge = px - 6.0;
        }
    }
    let file_galley = extras.main_file.filter(|s| !s.is_empty()).map(|f| {
        measure_text(
            &painter,
            &elide_middle(f, 32),
            FontId::monospace(theme::MONO_SMALL),
        )
    });
    if let Some(fg) = file_galley {
        let fx = right_edge - fg.size().x;
        if fx >= text_start + title_w + pulse_reserve + 12.0 {
            galley_mid_y(&painter, fx, cy, fg, p.text3.gamma_multiply(alpha));
            right_edge = fx - 8.0;
        }
    }
    let max_title_w = (right_edge - text_start - pulse_reserve).max(40.0);
    let text_color = (if active { p.text2 } else { p.text3 })
        .lerp_to_gamma(p.ink, h)
        .gamma_multiply(alpha);
    let t_rect = if active && title_w <= max_title_w {
        let w = paint_tabular(&painter, pos2(text_start, cy), title, &font, text_color);
        Rect::from_min_size(pos2(text_start, cy - 8.0), Vec2::new(w, 16.0))
    } else {
        paint_elided(
            &painter,
            pos2(text_start, cy),
            title,
            font,
            text_color,
            max_title_w,
        )
    };
    if active && alpha > 0.05 {
        paint_live_pulse(
            &painter,
            ui.ctx(),
            pos2((t_rect.right() + 10.0).min(right_edge - 6.0), cy),
            p,
            reduced,
        );
    }
    hand(resp)
        .on_hover_text("Recolher bloco de passos")
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_portuguese_and_english_lead_ins() {
        for phrase in [
            "Vou verificar os testes.",
            "Deixa eu abrir app/src/app.rs:",
            "Agora vou rodar cargo test...",
            "Primeiro vou ler o Cargo.toml.",
            "Vamos checar a configuração.",
            "Verificando os arquivos do projeto…",
            "Lendo app.rs, store.rs e theme.rs.",
            "Buscando referências de work_group.",
            "Checando o status do git.",
            "Inspecionando a saída do compilador.",
            "Let me run cargo test.",
            "I'll check Cargo.toml.",
            "I’ll inspect the terminal module.",
            "I will read src/main.rs:",
            "I'm going to search for usages.",
            "Checking the build output...",
            "Looking at src/terminal.rs.",
            "Reading the configuration file.",
            "Searching for minimap references.",
        ] {
            assert!(is_lead_in(phrase), "deveria ser lead-in: {phrase}");
        }
    }

    #[test]
    fn rejects_questions_multiline_long_and_substantive_reports() {
        let too_long = format!("Vou {}", "verificar ".repeat(20));
        for phrase in [
            "",
            "Vou verificar os testes?",
            "Let me check if this works?",
            "Vou abrir o arquivo.\nDepois edito.",
            too_long.as_str(),
            "Vou checar, mas note que o cache expira.",
            "Percebi um erro no parser.",
            "Encontrei o problema na linha 42.",
            "Vou avisar: encontrei dois bugs.",
            "I should note that the test is flaky.",
            "Looking at Cargo.toml, the build fails.",
            "Verificando o log, o teste falhou na linha 10.",
            "Vou rodar os testes. O resultado anterior falhou.",
            "# Resumo das mudanças",
            "- item da lista",
            "Estou pronto para ajudar.",
        ] {
            assert!(!is_lead_in(phrase), "NÃO deveria ser lead-in: {phrase}");
        }
    }

    #[test]
    fn lead_in_title_strips_openers_and_applies_sentence_case() {
        assert_eq!(
            lead_in_title("Agora vou verificar os testes."),
            "Verificar os testes"
        );
        assert_eq!(lead_in_title("Let me run cargo test."), "Run cargo test");
        assert_eq!(
            lead_in_title("Deixa eu ler o Cargo.toml:"),
            "Ler o Cargo.toml"
        );
        assert_eq!(
            lead_in_title("I’m going to inspect app.rs..."),
            "Inspect app.rs"
        );
        assert_eq!(lead_in_title("Primeiro, vou checar o PTY…"), "Checar o PTY");
        assert_eq!(
            lead_in_title("Verificando os testes..."),
            "Verificando os testes"
        );
        assert_eq!(
            lead_in_title("Estou lendo o terminal.rs."),
            "Lendo o terminal.rs"
        );
    }

    #[test]
    fn lead_in_title_strips_inline_markdown() {
        assert_eq!(
            lead_in_title("Vou verificar como fica em `src/theme.rs` agora."),
            "Verificar como fica em src/theme.rs agora"
        );
        assert_eq!(
            lead_in_title("Vou abrir **Cargo.toml** e __README.md__."),
            "Abrir Cargo.toml e README.md"
        );
        assert_eq!(
            lead_in_title("Vou ler [o guia](docs/guide.md) antes."),
            "Ler o guia antes"
        );
    }

    #[test]
    fn sticky_header_condition_checks_bounds_and_open_state() {
        assert!(should_stick_work_header(100.0, 60.0, 22.0, 200.0, 1.0));
        // Cabeçalho ainda visível.
        assert!(!should_stick_work_header(100.0, 100.0, 22.0, 200.0, 1.0));
        // Corpo quase acabando (<= clip_top + header_h + 10).
        assert!(!should_stick_work_header(100.0, 60.0, 22.0, 132.0, 1.0));
        // Bloco recolhido.
        assert!(!should_stick_work_header(100.0, 60.0, 22.0, 200.0, 0.0));
    }

    #[test]
    fn sticky_work_header_respects_reduced_motion_and_push_out() {
        let ctx = egui::Context::default();
        let mut clicked = false;
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(400.0, 600.0));
        let hdr = egui::Rect::from_min_max(egui::pos2(0.0, 96.0), egui::pos2(400.0, 118.0));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
            clicked = paint_sticky_work_header(
                ui,
                &theme::DARK,
                clip,
                hdr,
                220.0,
                egui::Rangef::new(0.0, 400.0),
                "Trabalhou por 3s",
                None,
                theme::DARK.danger,
                false,
                1.0,
                true,
                StickyExtra::default(),
                Id::unique("sticky-test"),
            );
        })
        .textures_delta
        .clear();
        assert!(!clicked);
    }
}
