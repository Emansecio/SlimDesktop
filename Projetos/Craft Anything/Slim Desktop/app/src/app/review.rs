//! Comentários inline em diffs (aba Mudanças e diffs na conversa) e faixa de revisão acima do composer.

use super::*;
use crate::workspace::{DiffKind, DiffLine};

const DISCARD_CONFIRM_SECS: u64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReviewLine {
    pub kind: DiffKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

impl ReviewLine {
    pub(super) fn from_diff(l: &DiffLine) -> Self {
        Self {
            kind: l.kind,
            old: l.old,
            new: l.new,
            text: l.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReviewComment {
    pub id: u64,
    pub scope: String,
    pub file: String,
    pub lines: Vec<ReviewLine>,
    pub text: String,
}

#[derive(Clone, Debug)]
pub(super) struct ReviewEditor {
    pub sid: u64,
    pub scope: String,
    pub file: String,
    pub start_idx: usize,
    pub end_idx: usize,
    pub draft: String,
    pub editing_id: Option<u64>,
    pub focus: bool,
}

#[derive(Clone, Debug)]
struct ReviewJump {
    file: String,
    staged: bool,
    target: Option<ReviewLine>,
}

/// Contexto de um bloco de diff que aceita comentários inline (`diff_view` ou `inline_diff`).
pub(super) struct DiffReviewCtx<'a> {
    pub sid: u64,
    pub scope: &'a str,
    pub file: &'a str,
    pub lines: &'a [DiffLine],
}

impl DiffReviewCtx<'_> {
    fn matches_editor(&self, e: &ReviewEditor) -> bool {
        e.sid == self.sid && e.scope == self.scope && e.file == self.file
    }

    fn matches_comment(&self, c: &ReviewComment) -> bool {
        c.scope == self.scope && c.file == self.file
    }
}

#[derive(Default)]
pub(super) struct ReviewState {
    next_id: u64,
    comments: HashMap<u64, Vec<ReviewComment>>,
    anchors: HashMap<u64, Option<usize>>,
    pub editor: Option<ReviewEditor>,
    discard_confirm: Option<(u64, Instant)>,
    pending_jump: Option<ReviewJump>,
}

pub(super) const CHANGES_STAGED: &str = "changes:staged";

fn line_span(iter: impl Iterator<Item = u32>) -> Option<(u32, u32)> {
    iter.fold(None, |acc, n| {
        Some(acc.map_or((n, n), |(lo, hi)| (lo.min(n), hi.max(n))))
    })
}

/// Rótulo legível da faixa de linhas comentadas (ex.: "linha 12", "linhas 12–15", "linhas removidas 3–4").
pub(super) fn range_label(lines: &[ReviewLine]) -> Option<String> {
    let fmt = |iter: Option<(u32, u32)>, one: &str, many: &str| {
        iter.map(|(lo, hi)| {
            if lo == hi {
                format!("{one} {lo}")
            } else {
                format!("{many} {lo}–{hi}")
            }
        })
    };
    fmt(
        line_span(lines.iter().filter_map(|l| l.new)),
        "linha",
        "linhas",
    )
    .or_else(|| {
        fmt(
            line_span(lines.iter().filter_map(|l| l.old)),
            "linha removida",
            "linhas removidas",
        )
    })
}

/// Ordena comentários pela ordem de entrada dos arquivos e depois pelo primeiro número de linha.
pub(super) fn order_comments(list: &[ReviewComment]) -> Vec<&ReviewComment> {
    let mut file_rank: HashMap<&str, usize> = HashMap::new();
    for c in list {
        let next = file_rank.len();
        file_rank.entry(c.file.as_str()).or_insert(next);
    }
    let first_line = |c: &ReviewComment| -> u32 {
        c.lines
            .iter()
            .filter_map(|l| l.new)
            .min()
            .or_else(|| c.lines.iter().filter_map(|l| l.old).min())
            .unwrap_or(u32::MAX)
    };
    let mut ordered: Vec<&ReviewComment> = list.iter().collect();
    ordered.sort_by_key(|c| (file_rank[c.file.as_str()], first_line(c), c.id));
    ordered
}

/// Formata os comentários ordenados em Markdown com arquivo, faixa, trecho `diff` e nota do usuário.
pub(super) fn format_review_prompt(list: &[ReviewComment]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let ordered = order_comments(list);
    let mut out = if ordered.len() == 1 {
        "Revise o ponto abaixo nas alterações:\n\n".to_string()
    } else {
        format!(
            "Revise os {} pontos abaixo nas alterações:\n\n",
            ordered.len()
        )
    };
    for (idx, c) in ordered.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        match range_label(&c.lines) {
            Some(lbl) => out.push_str(&format!("{}. `{}` ({lbl})\n", idx + 1, c.file)),
            None => out.push_str(&format!("{}. `{}`\n", idx + 1, c.file)),
        }
        if !c.lines.is_empty() {
            let fence = if c.lines.iter().any(|l| l.text.contains("```")) {
                "````"
            } else {
                "```"
            };
            out.push_str(&format!("{fence}diff\n"));
            for l in &c.lines {
                let prefix = match l.kind {
                    DiffKind::Add => "+",
                    DiffKind::Del => "-",
                    DiffKind::Same => " ",
                    DiffKind::Hunk => "@@ ",
                };
                out.push_str(prefix);
                out.push_str(&l.text);
                out.push('\n');
            }
            out.push_str(&format!("{fence}\n"));
        }
        out.push_str(c.text.trim());
        out.push('\n');
    }
    out
}

/// Monta o `LayoutJob` de uma linha de diff combinando realce de sintaxe e destaque por palavra.
pub(super) fn diff_line_job(
    l: &DiffLine,
    lang: &str,
    p: &Palette,
    font_size: f32,
    ink: Color32,
    max_width: f32,
) -> egui::text::LayoutJob {
    let font = FontId::monospace(font_size);
    if l.kind == DiffKind::Hunk {
        let text = if l.text.is_empty() {
            "⋯".to_string()
        } else {
            format!("⋯  {}", l.text)
        };
        return egui::text::LayoutJob::simple(text, font, ink, max_width);
    }
    let (expanded, hls) = expand_tabs_with_highlights(&l.text, &l.highlights);
    let hl_bg = match l.kind {
        DiffKind::Add => p.success.gamma_multiply(if p.dark { 0.32 } else { 0.26 }),
        DiffKind::Del => p.danger.gamma_multiply(if p.dark { 0.32 } else { 0.26 }),
        _ => Color32::TRANSPARENT,
    };
    let mut spans: Vec<(std::ops::Range<usize>, Color32)> = Vec::new();
    let base = if l.kind == DiffKind::Same {
        p.text2
    } else {
        ink
    };
    if !lang.is_empty() {
        let mut pos = 0;
        for (r, tok) in code_tokens(lang, &expanded) {
            if r.start > pos {
                spans.push((pos..r.start, base));
            }
            let c = if l.kind == DiffKind::Same {
                tok_color(tok, p).lerp_to_gamma(p.text2, 0.35)
            } else {
                tok_color(tok, p)
            };
            spans.push((r.clone(), c));
            pos = r.end;
        }
        if pos < expanded.len() {
            spans.push((pos..expanded.len(), base));
        }
    } else if !expanded.is_empty() {
        spans.push((0..expanded.len(), base));
    }

    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width;
    if spans.is_empty() {
        job.append("", 0.0, egui::TextFormat::simple(font, base));
        return job;
    }
    let mut hi = 0;
    for (span, fg) in spans {
        let mut cur = span.start;
        while cur < span.end {
            while hi < hls.len() && hls[hi].end <= cur {
                hi += 1;
            }
            let (next, lit) = if hl_bg.a() > 0 && hi < hls.len() && hls[hi].start < span.end {
                if cur < hls[hi].start {
                    (hls[hi].start.min(span.end), false)
                } else {
                    (hls[hi].end.min(span.end), true)
                }
            } else {
                (span.end, false)
            };
            let mut fmt = egui::TextFormat::simple(font.clone(), fg);
            if lit {
                fmt.background = hl_bg;
            }
            job.append(&expanded[cur..next], 0.0, fmt);
            cur = next;
        }
    }
    job
}

fn expand_tabs_with_highlights(
    raw: &str,
    highlights: &[std::ops::Range<usize>],
) -> (String, Vec<std::ops::Range<usize>>) {
    let valid = |r: &std::ops::Range<usize>| {
        r.start < r.end
            && r.end <= raw.len()
            && raw.is_char_boundary(r.start)
            && raw.is_char_boundary(r.end)
    };
    if !raw.contains('\t') {
        let hls = highlights.iter().filter(|r| valid(r)).cloned().collect();
        return (raw.to_string(), hls);
    }
    let mut expanded = String::with_capacity(raw.len() + 12);
    let mut map = vec![0usize; raw.len() + 1];
    for (idx, ch) in raw.char_indices() {
        let start_out = expanded.len();
        if ch == '\t' {
            expanded.push_str("    ");
        } else {
            expanded.push(ch);
        }
        for slot in &mut map[idx..idx + ch.len_utf8()] {
            *slot = start_out;
        }
    }
    map[raw.len()] = expanded.len();
    let hls = highlights
        .iter()
        .filter(|r| valid(r))
        .map(|r| map[r.start]..map[r.end])
        .collect();
    (expanded, hls)
}

fn match_line(a: &DiffLine, b: &ReviewLine) -> bool {
    a.kind == b.kind && a.old == b.old && a.new == b.new && a.text == b.text
}

fn find_fallback_line(
    lines: &[DiffLine],
    target: &ReviewLine,
    match_kind_on_nums: bool,
) -> Option<usize> {
    if (target.new.is_some() || target.old.is_some())
        && let Some(i) = lines.iter().position(|l| {
            l.old == target.old
                && l.new == target.new
                && (!match_kind_on_nums || l.kind == target.kind)
        })
    {
        return Some(i);
    }
    lines
        .iter()
        .position(|l| l.kind == target.kind && l.text == target.text)
}

fn comment_anchor_idx(c: &ReviewComment, lines: &[DiffLine], hint: Option<usize>) -> Option<usize> {
    let last = c.lines.last()?;
    if let Some(i) = hint.filter(|&i| lines.get(i).is_some_and(|l| match_line(l, last))) {
        return Some(i);
    }
    if !c.lines.is_empty()
        && let Some(start) = lines
            .windows(c.lines.len())
            .position(|w| w.iter().zip(&c.lines).all(|(a, b)| match_line(a, b)))
    {
        return Some(start + c.lines.len() - 1);
    }
    find_fallback_line(lines, last, true)
}

fn review_card(
    ui: &mut Ui,
    card_w: f32,
    fill: Color32,
    stroke: Color32,
    margin: Margin,
    spacing_y: f32,
    body: impl FnOnce(&mut Ui),
) {
    ui.add_space(theme::SPACE_XS);
    ui.horizontal(|ui| {
        ui.add_space(theme::SPACE_M);
        card(ui, fill, stroke, theme::RADIUS_S, margin, |ui| {
            ui.set_width(card_w);
            ui.spacing_mut().item_spacing.y = spacing_y;
            body(ui);
        });
    });
    ui.add_space(theme::SPACE_XS);
}

impl ReviewState {
    pub(super) fn has_inline_widgets(&self, sid: u64, scope: &str, file: &str) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| e.sid == sid && e.scope == scope && e.file == file)
            || self
                .comments
                .get(&sid)
                .is_some_and(|list| list.iter().any(|c| c.scope == scope && c.file == file))
    }

    pub(super) fn is_line_selected(&self, ctx: &DiffReviewCtx<'_>, idx: usize) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| ctx.matches_editor(e) && idx >= e.start_idx && idx <= e.end_idx)
    }

    pub(super) fn click_line(&mut self, ctx: &DiffReviewCtx<'_>, idx: usize, shift: bool) {
        if ctx.lines.get(idx).is_none_or(|l| l.kind == DiffKind::Hunk) {
            return;
        }
        if shift && let Some(ed) = self.editor.as_mut().filter(|e| ctx.matches_editor(e)) {
            ed.start_idx = ed.start_idx.min(idx);
            ed.end_idx = ed.end_idx.max(idx);
            ed.focus = true;
            return;
        }
        self.editor = Some(ReviewEditor {
            sid: ctx.sid,
            scope: ctx.scope.to_string(),
            file: ctx.file.to_string(),
            start_idx: idx,
            end_idx: idx,
            draft: String::new(),
            editing_id: None,
            focus: true,
        });
    }

    pub(super) fn save_editor(&mut self, lines: &[DiffLine]) -> bool {
        let Some(ed) = self.editor.take() else {
            return false;
        };
        let body = ed.draft.trim().to_string();
        if body.is_empty() {
            self.editor = Some(ed);
            return false;
        }
        if lines.is_empty() {
            return false;
        }
        let end = ed.end_idx.min(lines.len() - 1);
        let start = ed.start_idx.min(end);
        let captured: Vec<ReviewLine> = lines[start..=end]
            .iter()
            .filter(|l| l.kind != DiffKind::Hunk)
            .map(ReviewLine::from_diff)
            .collect();
        if let Some(id) = ed.editing_id {
            if let Some(c) = self
                .comments
                .get_mut(&ed.sid)
                .and_then(|list| list.iter_mut().find(|c| c.id == id))
            {
                c.text = body;
                if !captured.is_empty() {
                    c.lines = captured;
                }
                self.anchors.insert(id, Some(end));
            }
        } else {
            self.next_id += 1;
            let id = self.next_id;
            self.comments
                .entry(ed.sid)
                .or_default()
                .push(ReviewComment {
                    id,
                    scope: ed.scope,
                    file: ed.file,
                    lines: captured,
                    text: body,
                });
            self.anchors.insert(id, Some(end));
        }
        true
    }

    pub(super) fn remove_comment(&mut self, sid: u64, id: u64) {
        if let Some(list) = self.comments.get_mut(&sid) {
            list.retain(|c| c.id != id);
            if list.is_empty() {
                self.comments.remove(&sid);
            }
        }
        self.anchors.remove(&id);
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.editing_id == Some(id))
        {
            self.editor = None;
        }
    }

    /// Remove comentários e editor de revisão ligados a passos truncados (`step:{sid}:{idx}` com `idx >= cut`).
    pub(super) fn prune_step_from(&mut self, sid: u64, cut: usize) {
        let prefix = format!("step:{sid}:");
        let is_pruned = |scope: &str| {
            scope
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<usize>().ok())
                .is_some_and(|idx| idx >= cut)
        };
        let mut removed_ids = Vec::new();
        if let Some(list) = self.comments.get_mut(&sid) {
            list.retain(|c| {
                if is_pruned(&c.scope) {
                    removed_ids.push(c.id);
                    false
                } else {
                    true
                }
            });
            if list.is_empty() {
                self.comments.remove(&sid);
                if self.discard_confirm.is_some_and(|(s, _)| s == sid) {
                    self.discard_confirm = None;
                }
            }
        }
        for id in &removed_ids {
            self.anchors.remove(id);
        }
        if self.editor.as_ref().is_some_and(|e| {
            e.sid == sid
                && (is_pruned(&e.scope) || e.editing_id.is_some_and(|id| removed_ids.contains(&id)))
        }) {
            self.editor = None;
        }
    }

    /// Resolve um salto pendente do popup de revisão assim que o diff do arquivo estiver carregado.
    pub(super) fn take_jump(
        &mut self,
        file: &str,
        staged: bool,
        lines: &[DiffLine],
    ) -> Option<usize> {
        let jump = self.pending_jump.as_ref()?;
        if jump.file != file || jump.staged != staged || lines.is_empty() {
            return None;
        }
        let target = self.pending_jump.take()?.target?;
        lines
            .iter()
            .position(|l| match_line(l, &target))
            .or_else(|| find_fallback_line(lines, &target, false))
    }

    /// Botão `+` na calha esquerda de uma linha de diff (aparece no hover; `⇧+clique` amplia o intervalo).
    pub(super) fn paint_gutter_plus(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        ctx: &DiffReviewCtx<'_>,
        idx: usize,
        row_rect: egui::Rect,
        row_hovered: bool,
    ) {
        if ctx.lines.get(idx).is_none_or(|l| l.kind == DiffKind::Hunk) {
            return;
        }
        let btn_rect = egui::Rect::from_center_size(
            egui::pos2(
                row_rect.left() + 10.0,
                row_rect.top() + row_rect.height().min(20.0) / 2.0,
            ),
            Vec2::splat(16.0),
        );
        let resp = ui.interact(
            btn_rect,
            Id::unique(("rev-plus", ctx.sid, ctx.scope, idx)),
            Sense::click(),
        );
        let selected = self.is_line_selected(ctx, idx);
        if row_hovered || resp.hovered() || selected {
            let hot = resp.hovered() || selected;
            let h = anim(ui, resp.id.with("h"), resp.hovered());
            let fill = if hot { p.info } else { theme::raised_fill(p) };
            let fg = if hot {
                if p.dark { p.page } else { Color32::WHITE }
            } else {
                p.text2.lerp_to_gamma(p.ink, h)
            };
            let stroke = if hot {
                Stroke::NONE
            } else {
                Stroke::new(1.0, p.border_strong)
            };
            rect_box(ui.painter(), btn_rect, theme::RADIUS_XS, fill, stroke);
            paint_icon(ui.painter(), btn_rect.center(), "＋", 10.5, fg);
        }
        if hand(resp)
            .on_hover_text("Comentar esta linha (⇧+clique para intervalo)")
            .clicked()
        {
            self.click_line(ctx, idx, ui.input(|i| i.modifiers.shift));
        }
    }

    /// Resolve os índices ancorados quando há widgets para `ctx`.
    pub(super) fn refresh_for(&mut self, ctx: &DiffReviewCtx<'_>) -> (bool, HashSet<usize>) {
        let has = self.has_inline_widgets(ctx.sid, ctx.scope, ctx.file);
        let anchored = if has {
            self.refresh_anchors(ctx)
        } else {
            HashSet::new()
        };
        (has, anchored)
    }

    /// Pinta realce de seleção, `+` na calha e (se `show_cards`) cartões/editor após a linha.
    pub(super) fn paint_line_overlay(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        ctx: &DiffReviewCtx<'_>,
        row: (usize, egui::Rect, bool),
        max_w: f32,
        show_cards: bool,
    ) {
        let (idx, row_rect, row_hovered) = row;
        if show_cards && self.is_line_selected(ctx, idx) {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::ZERO, p.info.gamma_multiply(0.14));
        }
        self.paint_gutter_plus(ui, p, ctx, idx, row_rect, row_hovered);
        if show_cards {
            self.show_after_line(ui, p, ctx, idx, max_w);
        }
    }

    /// Resolve e atualiza os índices ancorados de todos os comentários deste arquivo uma única vez
    /// por quadro, evitando varreduras O(N^2 * C) linha a linha.
    pub(super) fn refresh_anchors(&mut self, ctx: &DiffReviewCtx<'_>) -> HashSet<usize> {
        let mut anchored_lines = HashSet::new();
        if let Some(ed) = self.editor.as_ref().filter(|e| ctx.matches_editor(e)) {
            anchored_lines.insert(ed.end_idx);
        }
        let editing_id = self.editor.as_ref().and_then(|e| e.editing_id);
        if let Some(list) = self.comments.get(&ctx.sid) {
            for c in list.iter().filter(|c| ctx.matches_comment(c)) {
                let hint = self.anchors.get(&c.id).copied().flatten();
                let resolved = comment_anchor_idx(c, ctx.lines, hint);
                self.anchors.insert(c.id, resolved);
                if let Some(idx) = resolved
                    && editing_id != Some(c.id)
                {
                    anchored_lines.insert(idx);
                }
            }
        }
        anchored_lines
    }

    /// Renderiza comentários salvos ancorados em `idx` e o editor inline quando `end_idx == idx`.
    pub(super) fn show_after_line(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        ctx: &DiffReviewCtx<'_>,
        idx: usize,
        max_width: f32,
    ) {
        let card_w = (max_width - 16.0).clamp(220.0, 560.0);
        let editing_id = self.editor.as_ref().and_then(|e| e.editing_id);
        let anchored: Vec<ReviewComment> = self
            .comments
            .get(&ctx.sid)
            .into_iter()
            .flatten()
            .filter(|c| ctx.matches_comment(c) && editing_id != Some(c.id))
            .filter(|c| match self.anchors.get(&c.id).copied() {
                Some(cached) => cached == Some(idx),
                None => comment_anchor_idx(c, ctx.lines, None) == Some(idx),
            })
            .cloned()
            .collect();

        let mut start_edit: Option<ReviewComment> = None;
        let mut delete_id: Option<u64> = None;
        for c in &anchored {
            review_card(
                ui,
                card_w,
                p.surface,
                p.border_strong,
                Margin::symmetric(10, 7),
                4.0,
                |ui| {
                    ui.horizontal(|ui| {
                        let lbl = range_label(&c.lines).unwrap_or_else(|| "comentário".into());
                        ui.label(RichText::new(lbl).size(theme::FS_CAPTION).color(p.text3));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if bar_icon(ui, "🗑", "Remover comentário", p).clicked() {
                                delete_id = Some(c.id);
                            }
                            if bar_icon(ui, "✏", "Editar comentário", p).clicked() {
                                start_edit = Some(c.clone());
                            }
                        });
                    });
                    wrap_label(
                        ui,
                        &c.text,
                        FontId::proportional(theme::FS_SMALL),
                        p.ink,
                        false,
                    );
                },
            );
        }
        if let Some(id) = delete_id {
            self.remove_comment(ctx.sid, id);
        }
        if let Some(c) = start_edit {
            let end = comment_anchor_idx(&c, ctx.lines, self.anchors.get(&c.id).copied().flatten())
                .unwrap_or(idx);
            self.editor = Some(ReviewEditor {
                sid: ctx.sid,
                scope: c.scope,
                file: c.file,
                start_idx: end.saturating_sub(c.lines.len().saturating_sub(1)),
                end_idx: end,
                draft: c.text,
                editing_id: Some(c.id),
                focus: true,
            });
        }

        if !self
            .editor
            .as_ref()
            .is_some_and(|e| ctx.matches_editor(e) && e.end_idx == idx)
        {
            return;
        }
        let mut save = false;
        let mut cancel = false;
        review_card(
            ui,
            card_w,
            theme::raised_fill(p),
            p.info.gamma_multiply(0.55),
            Margin::symmetric(10, 8),
            6.0,
            |ui| {
                let Some(ed) = self.editor.as_mut() else {
                    return;
                };
                let end = ed.end_idx.min(ctx.lines.len().saturating_sub(1));
                let start = ed.start_idx.min(end);
                let sel_lines: Vec<ReviewLine> = ctx.lines[start..=end]
                    .iter()
                    .filter(|l| l.kind != DiffKind::Hunk)
                    .map(ReviewLine::from_diff)
                    .collect();
                let (prefix, action_label) = if ed.editing_id.is_some() {
                    ("Editar comentário", "Salvar")
                } else {
                    ("Novo comentário", "Comentar")
                };
                let title = match range_label(&sel_lines) {
                    Some(lbl) => format!("{prefix} · {lbl}"),
                    None => prefix.into(),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(theme::FS_CAPTION).color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("⌘Enter salva · Esc cancela")
                                .size(theme::FS_CAPTION)
                                .color(p.text3),
                        );
                    });
                });
                let edit_id = Id::unique(("rev-edit", ed.sid, ed.scope.as_str()));
                if ui.ctx().memory(|m| m.has_focus(edit_id)) {
                    save |= consume_exact_key(ui, egui::Modifiers::COMMAND, Key::Enter);
                    cancel |= consume_exact_key(ui, egui::Modifiers::NONE, Key::Escape);
                }
                card(
                    ui,
                    p.code_bg,
                    p.border,
                    theme::RADIUS_XS,
                    Margin::symmetric(8, 6),
                    |ui| {
                        let resp = ui.add(
                            TextEdit::multiline(&mut ed.draft)
                                .id(edit_id)
                                .frame(egui::Frame::NONE)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(theme::FS_SMALL))
                                .hint_text(
                                    RichText::new("Escreva seu comentário de revisão…")
                                        .font(FontId::proportional(theme::FS_SMALL))
                                        .color(p.text3),
                                ),
                        );
                        if ed.focus {
                            resp.request_focus();
                            ed.focus = false;
                        }
                    },
                );
                let can_save = !ed.draft.trim().is_empty();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if Btn::new(action_label, Kind::Primary)
                        .small()
                        .enabled(can_save)
                        .show(ui, p)
                        .clicked()
                    {
                        save = true;
                    }
                    if Btn::new("Cancelar", Kind::Ghost)
                        .small()
                        .show(ui, p)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            },
        );
        if cancel {
            self.editor = None;
        } else if save {
            self.save_editor(ctx.lines);
        }
    }
}

impl App {
    /// Faixa de revisão acima do composer (`dock::STRIPS`): lista comentários, descarta ou envia o lote.
    pub(super) fn review_strip(&mut self, ui: &mut Ui, sid: u64) {
        let Some(list) = self.review.comments.get(&sid).filter(|l| !l.is_empty()) else {
            return;
        };
        let count = list.len();
        let ordered: Vec<ReviewComment> = order_comments(list).into_iter().cloned().collect();
        let p = self.theme.palette;
        let armed = match self.review.discard_confirm {
            Some((s, at))
                if s == sid && at.elapsed() < Duration::from_secs(DISCARD_CONFIRM_SECS) =>
            {
                ui.ctx().request_repaint_after(
                    Duration::from_secs(DISCARD_CONFIRM_SECS).saturating_sub(at.elapsed()),
                );
                true
            }
            _ => {
                if self.review.discard_confirm.is_some_and(|(s, _)| s == sid) {
                    self.review.discard_confirm = None;
                }
                false
            }
        };

        let mut do_send = false;
        let mut do_discard = false;
        let mut arm_discard = false;
        let mut remove_id: Option<u64> = None;
        let mut jump_to: Option<(String, bool, Option<ReviewLine>)> = None;

        dock_row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(DOCK_ROW_H);
                ui.spacing_mut().item_spacing.x = 6.0;
                let label = plural(count, "comentário", "comentários");
                let trigger = Btn::new(&label, Kind::Ghost)
                    .small()
                    .icon("✏", p.info)
                    .chevron()
                    .show(ui, &p);
                egui::Popup::menu(&trigger)
                    .align(egui::RectAlign::TOP_START)
                    .gap(6.0)
                    .show(|ui| {
                        ui.set_width(340.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for c in &ordered {
                                    let mut row_clicked = false;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let row_w = (ui.available_width() - 28.0).max(120.0);
                                        let (r, resp) = ui.allocate_exact_size(
                                            Vec2::new(row_w, 38.0),
                                            Sense::click(),
                                        );
                                        let h = hover_anim(ui, &resp);
                                        if h > 0.0 {
                                            rect_fill(
                                                ui.painter(),
                                                r,
                                                theme::RADIUS_S,
                                                p.hover.gamma_multiply(h),
                                            );
                                        }
                                        let meta = match range_label(&c.lines) {
                                            Some(lbl) => format!("{} · {lbl}", c.file),
                                            None => c.file.clone(),
                                        };
                                        let mono = FontId::monospace(theme::MONO_SMALL);
                                        let shown_meta =
                                            fit_middle(ui.painter(), &meta, &mono, row_w - 16.0);
                                        paint_elided(
                                            ui.painter(),
                                            egui::pos2(r.left() + 8.0, r.top() + 11.0),
                                            &shown_meta,
                                            mono,
                                            p.text2,
                                            row_w - 16.0,
                                        );
                                        let first = c
                                            .text
                                            .lines()
                                            .find(|l| !l.trim().is_empty())
                                            .unwrap_or("");
                                        paint_elided(
                                            ui.painter(),
                                            egui::pos2(r.left() + 8.0, r.bottom() - 11.0),
                                            first,
                                            FontId::proportional(theme::FS_SMALL),
                                            p.ink,
                                            row_w - 16.0,
                                        );
                                        focus_ring(ui, &resp, r, theme::RADIUS_S, &p);
                                        if hand(resp).clicked() {
                                            row_clicked = true;
                                        }
                                        if bar_icon(ui, "✕", "Remover comentário", &p).clicked()
                                        {
                                            remove_id = Some(c.id);
                                        }
                                    });
                                    if row_clicked {
                                        jump_to = Some((
                                            c.file.clone(),
                                            c.scope == CHANGES_STAGED,
                                            c.lines.last().cloned(),
                                        ));
                                        ui.close();
                                    }
                                }
                            });
                    });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if Btn::new("Enviar revisão", Kind::Primary)
                        .small()
                        .show(ui, &p)
                        .clicked()
                    {
                        do_send = true;
                    }
                    let (discard_lbl, discard_kind) = if armed {
                        ("Confirmar descarte", Kind::Danger)
                    } else {
                        ("Descartar", Kind::Quiet)
                    };
                    if Btn::new(discard_lbl, discard_kind)
                        .small()
                        .show(ui, &p)
                        .clicked()
                    {
                        if armed || count <= 1 {
                            do_discard = true;
                        } else {
                            arm_discard = true;
                        }
                    }
                });
            });
        });

        if let Some(id) = remove_id {
            self.review.remove_comment(sid, id);
        }
        if arm_discard {
            self.review.discard_confirm = Some((sid, Instant::now()));
        }
        if do_discard {
            self.clear_session_reviews(sid);
        }
        if do_send {
            let prompt = format_review_prompt(&ordered);
            if !prompt.is_empty() && self.waiting_held.contains_key(&sid) {
                self.toast("Confira ou cancele a fila pausada antes de enviar a revisão.");
            } else {
                self.clear_session_reviews(sid);
                if !prompt.is_empty() {
                    if self.busy(sid) {
                        self.queue_held.remove(&sid);
                        self.enqueue(sid, prompt);
                    } else if self.send_inner(sid, prompt) {
                        self.queue_held.remove(&sid);
                    }
                }
            }
        }
        if let Some((file, staged, target)) = jump_to {
            self.jump_to_review(ui.ctx(), sid, &file, staged, target);
        }
    }

    pub(in crate::app) fn jump_to_review(
        &mut self,
        ctx: &egui::Context,
        sid: u64,
        file: &str,
        staged: bool,
        target: Option<ReviewLine>,
    ) {
        let Some(proj) = self
            .store
            .session(sid)
            .and_then(|s| self.store.project(s.project_id))
            .cloned()
        else {
            return;
        };
        let ws_dir = self.active_workspace_dir(&proj);
        self.switch_ws_project(proj.id);
        self.sync_ws_dir(ctx, &ws_dir);
        let rel = super::rel_to_workspace(
            Path::new(file.trim_start_matches("./")),
            &ws_dir,
            &proj.path,
        );
        self.review.pending_jump = Some(ReviewJump {
            file: rel.clone(),
            staged,
            target,
        });
        self.swarm.ui.open = false;
        self.panel_swarm = false;
        let already = self.store.settings.show_workspace
            && self.ws.tab == Some(WsTab::Changes)
            && self.ws.diff.file.as_deref() == Some(rel.as_str())
            && self.ws.diff.staged == staged;
        if !already {
            self.show_file_diff_mode(ctx, sid, &rel, staged);
        }
    }

    /// Remove todos os comentários e o editor de revisão ligados à sessão excluída.
    pub(super) fn clear_session_reviews(&mut self, sid: u64) {
        if let Some(removed) = self.review.comments.remove(&sid) {
            for c in removed {
                self.review.anchors.remove(&c.id);
            }
        }
        if self.review.editor.as_ref().is_some_and(|e| e.sid == sid) {
            self.review.editor = None;
        }
        if self.review.discard_confirm.is_some_and(|(s, _)| s == sid) {
            self.review.discard_confirm = None;
        }
    }
}
