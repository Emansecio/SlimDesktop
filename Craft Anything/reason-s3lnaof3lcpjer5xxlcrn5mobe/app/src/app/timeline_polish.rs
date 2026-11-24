//! Polimento da linha do tempo da conversa:
//! 1. Detecção e limpeza de frases curtas de introdução ("Vou verificar...", "Let me run...")
//!    antes de chamadas de ferramenta, para fundi-las ao cabeçalho do bloco de passos.
//! 2. Cabeçalho fixo (sticky) no topo da área visível enquanto um bloco de passos longo rola.

use super::*;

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

/// Detecta frases curtas de 1 linha anunciando o próximo passo (PT/EN) antes de chamadas de
/// ferramenta, excluindo perguntas e relatos/achados substantivos.
pub(super) fn is_lead_in(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.chars().count() > MAX_LEAD_IN_CHARS
        || trimmed.ends_with('?')
    {
        return false;
    }
    if trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("```")
    {
        return false;
    }
    // Mais de uma frase na mesma linha indica explicação/relato, não apenas anúncio.
    if trimmed.contains(". ") || trimmed.contains("! ") {
        return false;
    }
    let low = normalize_for_match(trimmed);
    if SUBSTANTIVE_MARKERS.iter().any(|m| low.contains(m)) {
        return false;
    }
    if let Some(prefix) = STRIP_OPENERS.iter().find(|p| low.starts_with(*p)) {
        let rest = low[prefix.len()..]
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ':' | '…'));
        return !rest.is_empty();
    }
    let gerund_src = low.strip_prefix("estou ").unwrap_or(low.as_str());
    if let Some(prefix) = GERUND_OPENERS.iter().find(|p| gerund_src.starts_with(*p)) {
        let rest = gerund_src[prefix.len()..]
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ':' | '…'));
        if rest.is_empty() {
            return false;
        }
        // "Looking at X, Y fails" tem uma constatação após a vírgula — não é simples anúncio.
        if let Some((_, after_comma)) = rest.split_once(',')
            && GERUND_FINDING_WORDS
                .iter()
                .any(|w| has_word(after_comma, w))
        {
            return false;
        }
        return true;
    }
    false
}

/// Limpa uma frase de introdução removendo o abridor conversacional, aplicando maiúscula apenas
/// na primeira letra e retirando pontuação final (`.`, `:`, `…`).
pub(super) fn lead_in_title(text: &str) -> String {
    let trimmed = text.trim();
    let low = normalize_for_match(trimmed);
    let strip_prefix = STRIP_OPENERS
        .iter()
        .copied()
        .find(|p| low.starts_with(p))
        .or_else(|| {
            low.strip_prefix("estou ")
                .filter(|rest| GERUND_OPENERS.iter().any(|g| rest.starts_with(g)))
                .map(|_| "estou ")
        });
    let body = if let Some(prefix) = strip_prefix {
        // Mapeia o tamanho em caracteres do prefixo sobre a string original para preservar o case.
        let skip_chars = prefix.chars().count();
        let byte_idx = trimmed
            .char_indices()
            .nth(skip_chars)
            .map_or(trimmed.len(), |(idx, _)| idx);
        trimmed[byte_idx..].trim_start()
    } else {
        trimmed
    };
    let clean = body.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ':' | '…'));
    let mut chars = clean.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(clean.len());
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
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

/// Pinta um cabeçalho fixo no topo de `clip_rect` quando o cabeçalho real de um `work_group`
/// aberto já rolou para fora da tela mas o corpo ainda continua visível. Devolve `true` se
/// clicado (para recolher o bloco).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_sticky_work_header(
    ui: &mut Ui,
    p: &Palette,
    clip_rect: egui::Rect,
    header_rect: egui::Rect,
    body_bottom: f32,
    col_x_range: egui::Rangef,
    title: &str,
    fail_label: Option<&str>,
    fail_color: Color32,
    active: bool,
    open_f: f32,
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
    let bar_h = (header_rect.height() + 4.0).max(26.0);
    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(col_x_range.min, clip_rect.top()),
        egui::pos2(col_x_range.max, clip_rect.top() + bar_h),
    );
    let sticky_id = id.with("sticky");
    let resp = ui.interact(bar_rect, sticky_id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, true, title));
    let h = anim(ui, sticky_id.with("hover"), resp.hovered());

    // Camada acima do scroll e do degradê de topo, mas abaixo de menus e diálogos (`Order::Foreground`).
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            sticky_id.with("layer"),
        ))
        .with_clip_rect(clip_rect);

    painter.rect_filled(bar_rect, CornerRadius::ZERO, p.page);
    if h > 0.01 {
        let pill = bar_rect.shrink2(Vec2::new(0.0, 2.0));
        painter.rect_filled(
            pill,
            CornerRadius::same(theme::ROW_RADIUS),
            p.hover.gamma_multiply(h),
        );
    }
    painter.hline(
        bar_rect.x_range(),
        bar_rect.bottom(),
        Stroke::new(1.0, p.border),
    );

    let cy = bar_rect.center().y;
    paint_chevron(
        &painter,
        egui::pos2(bar_rect.left() + 7.0, cy),
        open_f,
        p.text3.lerp_to_gamma(p.ink, h),
    );

    let font = FontId::proportional(theme::FS_UI);
    let fail_g = fail_label
        .filter(|s| !s.is_empty())
        .map(|s| painter.layout_no_wrap(s.to_owned(), font.clone(), fail_color));
    let fail_w = fail_g.as_ref().map_or(0.0, |g| g.size().x);
    let text_color = if active {
        p.text2.lerp_to_gamma(p.ink, h)
    } else {
        p.text3.lerp_to_gamma(p.ink, h)
    };
    let max_title_w = (bar_rect.width() - 24.0 - fail_w).max(40.0);
    let t_rect = paint_elided(
        &painter,
        egui::pos2(bar_rect.left() + 18.0, cy),
        title,
        font,
        text_color,
        max_title_w,
    );
    if let Some(g) = fail_g {
        painter.galley(
            egui::pos2(t_rect.right(), cy - g.size().y / 2.0),
            g,
            fail_color,
        );
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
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
    fn sticky_header_condition_checks_bounds_and_open_state() {
        assert!(should_stick_work_header(100.0, 60.0, 22.0, 200.0, 1.0));
        // Cabeçalho ainda visível.
        assert!(!should_stick_work_header(100.0, 100.0, 22.0, 200.0, 1.0));
        // Corpo quase acabando (<= clip_top + header_h + 10).
        assert!(!should_stick_work_header(100.0, 60.0, 22.0, 132.0, 1.0));
        // Bloco recolhido.
        assert!(!should_stick_work_header(100.0, 60.0, 22.0, 200.0, 0.0));
    }
}
