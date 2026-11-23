//! Minimapa discreto na borda direita da conversa: mostra cada turno da pessoa, turnos que
//! editaram arquivos, erros, ocorrências da busca (`⌘F`) e a faixa visível, permitindo navegar
//! por clique ou arraste.

use super::*;

const RAIL_W: f32 = 18.0;
const RAIL_PAD_Y: f32 = 8.0;
const RAIL_RIGHT_INSET: f32 = 4.0;
const HOVER_RADIUS_PX: f32 = 8.0;
const PREVIEW_MAX_CHARS: usize = 90;

/// Entrada leve no minimapa (normalmente um turno da pessoa, ou uma ocorrência da busca).
#[derive(Clone, Debug)]
pub(super) struct MinimapEntry {
    pub y_frac: f32,
    pub edited: bool,
    pub has_error: bool,
    pub is_find_hit: bool,
    pub preview: String,
    pub at_ms: u64,
}

/// Fração `(topo, base)` da janela visível dentro da altura total do conteúdo, em `0.0..=1.0`.
pub(super) fn viewport_band(scroll_y: f32, viewport_h: f32, content_h: f32) -> (f32, f32) {
    if content_h <= 0.0 || viewport_h <= 0.0 {
        return (0.0, 1.0);
    }
    let top = (scroll_y / content_h).clamp(0.0, 1.0);
    let bot = ((scroll_y + viewport_h) / content_h).clamp(top, 1.0);
    (top, bot)
}

/// Converte a posição vertical do ponteiro no trilho em `scroll_y` alvo, limitado a
/// `0.0..=(content_h - viewport_h)`.
pub(super) fn scroll_for_pointer(
    pointer_y: f32,
    rail_top: f32,
    rail_height: f32,
    viewport_h: f32,
    content_h: f32,
) -> f32 {
    let max_scroll = (content_h - viewport_h).max(0.0);
    if rail_height <= 0.0 || max_scroll <= 0.0 {
        return 0.0;
    }
    let frac = ((pointer_y - rail_top) / rail_height).clamp(0.0, 1.0);
    (frac * content_h - viewport_h * 0.5).clamp(0.0, max_scroll)
}

/// Índice do marcador mais próximo de `pointer_y` dentro de `max_dist_px`.
pub(super) fn nearest_tick(
    entries: &[MinimapEntry],
    pointer_y: f32,
    rail_top: f32,
    rail_height: f32,
    max_dist_px: f32,
) -> Option<usize> {
    if rail_height <= 0.0 || max_dist_px < 0.0 {
        return None;
    }
    let mut best: Option<(usize, f32, bool)> = None;
    for (idx, entry) in entries.iter().enumerate() {
        let y = rail_top + entry.y_frac.clamp(0.0, 1.0) * rail_height;
        let dist = (y - pointer_y).abs();
        if dist > max_dist_px {
            continue;
        }
        let has_preview = !entry.preview.trim().is_empty();
        let better = match best {
            None => true,
            Some((_, best_dist, best_has_preview)) => {
                dist + 0.01 < best_dist || ((dist - best_dist).abs() <= 0.01 && has_preview && !best_has_preview)
            }
        };
        if better {
            best = Some((idx, dist, has_preview));
        }
    }
    best.map(|(idx, _, _)| idx)
}

/// Primeira linha não vazia do texto, com espaços colapsados e limitada a `max_chars` caracteres.
pub(super) fn first_line_preview(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return String::new();
    }
    let mut normalized = String::with_capacity(line.len().min(max_chars + 4));
    let mut prev_space = false;
    let mut count = 0usize;
    let mut truncated = false;
    for ch in line.chars() {
        let is_sp = ch.is_whitespace();
        if is_sp {
            if prev_space {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if count >= max_chars {
            truncated = true;
            break;
        }
        normalized.push(if is_sp { ' ' } else { ch });
        count += 1;
    }
    if truncated {
        while normalized.chars().count() >= max_chars && !normalized.is_empty() {
            normalized.pop();
        }
        while normalized.ends_with(' ') {
            normalized.pop();
        }
        normalized.push('…');
    }
    normalized
}

/// Desenha o minimapa na borda direita de `inner_rect`. Devolve `Some(scroll_y)` quando a pessoa
/// clica ou arrasta para navegar na conversa.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_minimap(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    inner_rect: egui::Rect,
    scroll_y: f32,
    content_h: f32,
    entries: &[MinimapEntry],
    offset_s: i64,
    now_ms: u64,
) -> Option<f32> {
    let viewport_h = inner_rect.height();
    if content_h <= viewport_h * 1.8 || entries.len() < 2 || inner_rect.width() < 120.0 {
        return None;
    }
    let rail = egui::Rect::from_min_max(
        egui::pos2(inner_rect.right() - RAIL_W - RAIL_RIGHT_INSET, inner_rect.top() + RAIL_PAD_Y),
        egui::pos2(inner_rect.right() - RAIL_RIGHT_INSET, inner_rect.bottom() - RAIL_PAD_Y),
    );
    if rail.height() < 32.0 {
        return None;
    }

    let resp = ui.interact(rail, id, Sense::click_and_drag());
    let hover = anim(ui, id.with("hover"), resp.hovered() || resp.dragged());
    let painter = ui.painter().with_clip_rect(inner_rect);

    // Fundo discreto só aparece ao aproximar o ponteiro.
    if hover > 0.01 {
        let rail_bg = p.hover.gamma_multiply(hover * 0.9);
        painter.rect_filled(rail, CornerRadius::same(theme::RADIUS_S), rail_bg);
    }

    // Faixa sutil da janela visível.
    let (top_f, bot_f) = viewport_band(scroll_y, viewport_h, content_h);
    let raw_top = rail.top() + top_f * rail.height();
    let raw_bot = rail.top() + bot_f * rail.height();
    let band_h = (raw_bot - raw_top).max(14.0).min(rail.height());
    let band_top = raw_top.min(rail.bottom() - band_h).max(rail.top());
    let band = egui::Rect::from_min_max(
        egui::pos2(rail.left() + 1.0, band_top),
        egui::pos2(rail.right() - 1.0, band_top + band_h),
    );
    let band_fill = p.ink.gamma_multiply(0.06 + 0.06 * hover);
    let band_stroke = Stroke::new(1.0, p.border.gamma_multiply(0.55 + 0.45 * hover));
    painter.rect(band, CornerRadius::same(theme::RADIUS_XS), band_fill, band_stroke, egui::StrokeKind::Inside);

    // Identifica o marcador sob o ponteiro (para realce e dica).
    let hovered_idx = if resp.hovered() {
        ui.input(|i| i.pointer.hover_pos())
            .and_then(|pos| nearest_tick(entries, pos.y, rail.top(), rail.height(), HOVER_RADIUS_PX))
    } else {
        None
    };

    // Desenha um traço por turno e traços finos extras para ocorrências de ⌘F.
    let base_alpha = 0.55 + 0.40 * hover;
    for (idx, entry) in entries.iter().enumerate() {
        let y = rail.top() + entry.y_frac.clamp(0.0, 1.0) * rail.height();
        let is_hot = hovered_idx == Some(idx);
        let standalone_find = entry.is_find_hit && entry.preview.is_empty() && !entry.edited && !entry.has_error;

        if !standalone_find {
            let (mut w, h, color): (f32, f32, Color32) = if entry.has_error {
                (11.0, 2.5, p.danger)
            } else if entry.edited {
                (11.0, 2.5, p.accent.lerp_to_gamma(p.ink, 0.35))
            } else {
                (6.0, 2.0, p.text3)
            };
            if is_hot {
                w = (w + 2.5).min(rail.width() - 3.0);
            }
            let alpha = if is_hot { 1.0 } else { base_alpha };
            let tick = egui::Rect::from_min_max(
                egui::pos2(rail.right() - 2.0 - w, y - h * 0.5),
                egui::pos2(rail.right() - 2.0, y + h * 0.5),
            );
            painter.rect_filled(tick, CornerRadius::same(theme::RADIUS_XXS), color.gamma_multiply(alpha));
        }

        if entry.is_find_hit {
            let fw = if standalone_find { 12.0 } else { 4.0 };
            let fx0 = if standalone_find { rail.right() - 2.0 - fw } else { rail.left() + 2.0 };
            let find_tick = egui::Rect::from_min_max(
                egui::pos2(fx0, y - 0.75),
                egui::pos2(fx0 + fw, y + 0.75),
            );
            painter.rect_filled(find_tick, CornerRadius::same(theme::RADIUS_XXS), p.info.gamma_multiply(if is_hot { 1.0 } else { 0.85 }));
        }
    }

    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(idx) = hovered_idx {
        let entry = &entries[idx];
        let preview = first_line_preview(&entry.preview, PREVIEW_MAX_CHARS);
        let headline = if preview.is_empty() {
            "Ocorrência da busca".to_string()
        } else {
            preview
        };
        let mut meta = Vec::new();
        if entry.at_ms > 0 {
            meta.push(store::clock(entry.at_ms, offset_s));
            meta.push(store::relative_time(entry.at_ms, now_ms));
        }
        if entry.edited {
            meta.push("editou arquivos".into());
        }
        if entry.has_error {
            meta.push("com erro".into());
        }
        let tip = if meta.is_empty() {
            headline
        } else {
            format!("{headline}\n{}", meta.join(" · "))
        };
        resp.clone().on_hover_text(tip);
    }

    let max_scroll = (content_h - viewport_h).max(0.0);
    if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        return Some(scroll_for_pointer(pos.y, rail.top(), rail.height(), viewport_h, content_h));
    }
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        if let Some(idx) = nearest_tick(entries, pos.y, rail.top(), rail.height(), HOVER_RADIUS_PX) {
            let target = (entries[idx].y_frac.clamp(0.0, 1.0) * content_h - 24.0).clamp(0.0, max_scroll);
            return Some(target);
        }
        return Some(scroll_for_pointer(pos.y, rail.top(), rail.height(), viewport_h, content_h));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(y_frac: f32, preview: &str) -> MinimapEntry {
        MinimapEntry {
            y_frac,
            edited: false,
            has_error: false,
            is_find_hit: false,
            preview: preview.into(),
            at_ms: 0,
        }
    }

    #[test]
    fn viewport_band_computes_and_clamps_fractions() {
        let (t, b) = viewport_band(500.0, 400.0, 2000.0);
        assert!((t - 0.25).abs() < 1e-5);
        assert!((b - 0.45).abs() < 1e-5);

        let (t2, b2) = viewport_band(-100.0, 600.0, 2000.0);
        assert_eq!(t2, 0.0);
        assert!((b2 - 0.25).abs() < 1e-5);
        assert_eq!(viewport_band(2500.0, 400.0, 2000.0), (1.0, 1.0));
        assert_eq!(viewport_band(0.0, 400.0, 0.0), (0.0, 1.0));
    }

    #[test]
    fn scroll_for_pointer_centers_and_clamps_within_bounds() {
        // Topo do trilho -> 0; base do trilho -> content_h - viewport_h.
        assert_eq!(scroll_for_pointer(10.0, 10.0, 200.0, 500.0, 2000.0), 0.0);
        assert_eq!(scroll_for_pointer(210.0, 10.0, 200.0, 500.0, 2000.0), 1500.0);
        // Meio do trilho (frac=0.5) -> 1000 - 250 = 750.
        assert!((scroll_for_pointer(110.0, 10.0, 200.0, 500.0, 2000.0) - 750.0).abs() < 1e-4);
        // Ponteiro fora dos limites continua respeitando o clamp.
        assert_eq!(scroll_for_pointer(-100.0, 10.0, 200.0, 500.0, 2000.0), 0.0);
        assert_eq!(scroll_for_pointer(999.0, 10.0, 200.0, 500.0, 2000.0), 1500.0);
    }

    #[test]
    fn nearest_tick_respects_radius_and_prefers_preview_on_tie() {
        let entries = vec![
            sample_entry(0.1, "Primeiro turno"),
            sample_entry(0.5, ""),
            sample_entry(0.5, "Turno do meio"),
            sample_entry(0.9, "Último turno"),
        ];
        // rail_top = 0, rail_height = 100 => ticks em y = 10, 50, 50, 90.
        assert_eq!(nearest_tick(&entries, 13.0, 0.0, 100.0, 8.0), Some(0));
        assert_eq!(nearest_tick(&entries, 50.0, 0.0, 100.0, 8.0), Some(2));
        assert_eq!(nearest_tick(&entries, 30.0, 0.0, 100.0, 8.0), None);
        assert_eq!(nearest_tick(&entries, 97.5, 0.0, 100.0, 8.0), Some(3));
    }

    #[test]
    fn first_line_preview_trims_collapses_spaces_and_truncates_utf8() {
        assert_eq!(first_line_preview("\n   \n  Corrigir   o  botão   \nsegunda linha", 90), "Corrigir o botão");
        let long = "ação ".repeat(30);
        let cut = first_line_preview(&long, 20);
        assert!(cut.chars().count() <= 20);
        assert!(cut.ends_with('…'));
        assert_eq!(first_line_preview("   ", 90), "");
    }
}
