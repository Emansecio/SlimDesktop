use super::*;
use crate::fmt::{compact_secs, compact_tokens_short};

pub(super) const DETAIL_ROOMY_W: f32 = 520.0;
const SUB_ROW_H: f32 = 26.0;
const SUB_ROW_LIVE_H: f32 = 42.0;
const SUB_ICON_X: f32 = 12.0;
pub(super) const SUB_TEXT_X: f32 = 27.0;
const SUB_ACT_BTN: f32 = 20.0;
const SUB_HOLD_S: f32 = 0.5;
const SUB_SETTLE_S: f32 = 1.2;
const SUB_GLOW_S: f32 = 0.7;

pub(super) fn subagent_status_style(
    status: SubagentStatus,
    p: &Palette,
) -> (Color32, &'static str) {
    match status {
        SubagentStatus::Queued => (p.text3, "Na fila"),
        SubagentStatus::Running => (p.accent, "Rodando"),
        SubagentStatus::Paused => (p.warning, "Pausado"),
        SubagentStatus::Completed => (p.success, "Concluído"),
        SubagentStatus::Cancelled => (p.text3, "Cancelado"),
        SubagentStatus::Failed => (p.danger, "Falhou"),
    }
}

pub(super) fn paint_subagent_status_icon(
    ui: &mut Ui,
    c: Pos2,
    status: SubagentStatus,
    p: &Palette,
    reduce: bool,
) {
    if status == SubagentStatus::Running && !reduce {
        spinner(ui, c, 4.2, p.accent);
        return;
    }
    let pt = ui.painter().clone();
    paint_status_glyph(
        ui,
        &pt,
        c,
        status,
        subagent_status_style(status, p).0,
        false,
    );
}

fn paint_status_glyph(
    ui: &Ui,
    pt: &Painter,
    c: Pos2,
    status: SubagentStatus,
    color: Color32,
    pulse: bool,
) {
    match status {
        SubagentStatus::Running => {
            pt.circle_filled(c, 3.2, color);
            if pulse {
                swarm_panel::paint_live_pulse(ui, pt, c, 3.2, color);
            }
        }
        SubagentStatus::Queued => {
            pt.circle_stroke(c, 3.2, Stroke::new(1.2, color));
        }
        SubagentStatus::Paused => paint_pause_bars(pt, c, 4.0, color),
        SubagentStatus::Completed => paint_icon(pt, c, "ok", 12.0, color),
        SubagentStatus::Cancelled => paint_icon(pt, c, "✕", 10.5, color),
        SubagentStatus::Failed => paint_icon(pt, c, "fail", 12.0, color),
    }
}

fn paint_pause_bars(pt: &Painter, c: Pos2, h: f32, color: Color32) {
    for dx in [-1.8, 1.8] {
        pt.line_segment(
            [pos2(c.x + dx, c.y - h), pos2(c.x + dx, c.y + h)],
            Stroke::new(1.5, color),
        );
    }
}

pub(super) fn queue_note(sub: &SubagentInfo) -> Option<String> {
    (sub.status.is_active() && sub.queued_messages > 0)
        .then(|| format!("{} na fila", sub.queued_messages))
}

pub(super) fn subagent_step_duration(
    step: &crate::slim::SubagentStep,
    sub_elapsed_ms: u64,
    sub_active: bool,
) -> String {
    if step.running {
        let live_ms = if sub_active {
            sub_elapsed_ms.saturating_sub(step.started_elapsed_ms)
        } else {
            0
        };
        return if live_ms >= 1000 {
            fmt_ms(live_ms)
        } else {
            String::new()
        };
    }
    match step.duration_ms {
        0 => String::new(),
        1..=999 => format!("{} ms", step.duration_ms),
        ms => fmt_ms(ms),
    }
}

pub(super) fn subagent_step_parts(step: &crate::slim::SubagentStep) -> (&str, &str) {
    let kind = ToolKind::from_name(&step.name);
    let verb = if step.running {
        kind.running_verb()
    } else {
        kind.verb()
    }
    .unwrap_or(&step.name);
    (verb, step.target.lines().next().unwrap_or("").trim())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SubagentTimelineItem {
    Single(usize),
    ExploreGroup {
        start: usize,
        len: usize,
        summary: String,
    },
}

pub(super) fn group_subagent_steps(
    steps: &[crate::slim::SubagentStep],
) -> Vec<SubagentTimelineItem> {
    let is_foldable = |s: &crate::slim::SubagentStep| {
        !s.running && !s.is_error && ToolKind::from_name(&s.name).is_explore()
    };
    let mut out = Vec::with_capacity(steps.len());
    let mut i = 0;
    while i < steps.len() {
        if is_foldable(&steps[i]) {
            let start = i;
            let (mut reads, mut searches, mut analyses) = (0usize, 0usize, 0usize);
            while i < steps.len() && is_foldable(&steps[i]) {
                match ToolKind::from_name(&steps[i].name) {
                    ToolKind::Read => reads += 1,
                    ToolKind::Search => searches += 1,
                    ToolKind::CodeIntel => analyses += 1,
                    _ => {}
                }
                i += 1;
            }
            if i - start >= 2 {
                let mut parts = Vec::new();
                if reads > 0 {
                    parts.push(format!("leu {}", plural(reads, "arquivo", "arquivos")));
                }
                if searches > 0 {
                    parts.push(format!("fez {}", plural(searches, "busca", "buscas")));
                }
                if analyses > 0 {
                    parts.push(format!("fez {}", plural(analyses, "análise", "análises")));
                }
                out.push(SubagentTimelineItem::ExploreGroup {
                    start,
                    len: i - start,
                    summary: parts.join(" · "),
                });
            } else {
                out.push(SubagentTimelineItem::Single(start));
            }
        } else {
            out.push(SubagentTimelineItem::Single(i));
            i += 1;
        }
    }
    out
}

fn paint_accent_callout(
    ui: &mut Ui,
    indent: f32,
    colors: (Color32, Color32, Color32),
    bar_inset: f32,
    margin: Margin,
    body: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        let fr = card(ui, colors.0, colors.1, theme::BLOCK_RADIUS, margin, body)
            .response
            .rect;
        ui.painter().vline(
            fr.left() + 1.5,
            (fr.top() + bar_inset)..=(fr.bottom() - bar_inset),
            Stroke::new(2.0, colors.2),
        );
    });
}

pub(super) fn paint_subagent_controls(
    ui: &mut Ui,
    status: SubagentStatus,
    p: &Palette,
    cancel_kind: Kind,
    pause_kind: Kind,
) -> Option<SubAct> {
    if !status.is_active() {
        return None;
    }
    let mut act = None;
    if btn_sm(ui, "Cancelar", cancel_kind, p).clicked() {
        act = Some(SubAct::Cancel);
    }
    let (lbl_txt, kind, next) = if status == SubagentStatus::Paused {
        ("Retomar", Kind::Secondary, SubAct::Resume)
    } else {
        ("Pausar", pause_kind, SubAct::Pause)
    };
    if btn_sm(ui, lbl_txt, kind, p).clicked() {
        act = Some(next);
    }
    act
}

pub(super) fn paint_subagent_live_activity(
    ui: &mut Ui,
    sub: &SubagentInfo,
    idle_color: Color32,
    p: &Palette,
    reduce: bool,
) {
    let live_lbl = subagent_now_line(sub).unwrap_or_else(|| sub.activity.clone());
    if live_lbl.is_empty() {
        return;
    }
    if sub.status == SubagentStatus::Running && !reduce {
        shimmer(ui, &live_lbl, theme::FS_SMALL, p, reduce);
    } else {
        lbl(ui, live_lbl, theme::FS_SMALL, idle_color);
    }
}

pub(super) fn paint_delegated_task_card(ui: &mut Ui, p: &Palette, margin: Margin, text: &str) {
    card(ui, p.surface, p.border, theme::CARD_RADIUS, margin, |ui| {
        lbl(ui, "Tarefa delegada", theme::FS_CAPTION, p.text3);
        ui.add_space(theme::SPACE_XXS);
        wrap_label(
            ui,
            text,
            FontId::proportional(theme::FS_SMALL),
            p.text2,
            false,
        );
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_subagent_step_row(
    ui: &mut Ui,
    id_salt: Id,
    step: &crate::slim::SubagentStep,
    sub: &SubagentInfo,
    sub_elapsed_ms: u64,
    indent: f32,
    p: &Palette,
    reduce: bool,
) {
    let has_preview = !step.preview.trim().is_empty();
    let open_id = id_salt.with(("step-open", &step.id));
    let expanded = has_preview && temp_flag(ui, open_id);
    let sense = if has_preview && !step.running {
        Sense::click()
    } else {
        Sense::hover()
    };
    let open_file_path = matches!(
        ToolKind::from_name(&step.name),
        ToolKind::Read | ToolKind::Edit
    )
    .then(|| {
        let raw = step.target.lines().next().unwrap_or("").trim();
        let path = raw.split(':').next().unwrap_or(raw).trim();
        (!path.is_empty()).then_some(path)
    })
    .flatten();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), sense);
    let mut opened_file = false;
    let mut right_edge = r.right() - 4.0;
    if let Some(path) = open_file_path {
        let open_r =
            Rect::from_center_size(pos2(right_edge - 9.0, r.center().y), Vec2::splat(18.0));
        let open_resp = ui.interact(
            open_r,
            id_salt.with(("step-open-file", &step.id)),
            Sense::click(),
        );
        let oh = anim(
            ui,
            id_salt.with(("step-open-h", &step.id)),
            open_resp.hovered(),
        );
        if oh > 0.0 {
            rect_fill(
                ui.painter(),
                open_r,
                theme::RADIUS_S,
                p.border.gamma_multiply(oh),
            );
        }
        paint_text(
            ui.painter(),
            open_r.center(),
            egui::Align2::CENTER_CENTER,
            "↗",
            FontId::proportional(11.0),
            p.text3.lerp_to_gamma(p.ink, oh),
        );
        if hand(open_resp)
            .on_hover_text(format!("Abrir {path}"))
            .clicked()
        {
            set_temp(ui.ctx(), file_request_id(), path.to_string());
            opened_file = true;
        }
        right_edge -= 22.0;
    }
    if has_preview && !step.running {
        row_hover(ui, ui.painter(), r, &resp, theme::ROW_RADIUS, p);
        if !opened_file
            && hand(resp)
                .on_hover_text("Mostrar prévia da saída")
                .clicked()
        {
            set_temp(ui.ctx(), open_id, !expanded);
        }
    }
    let ic_pos = pos2(r.left() + 8.0 + indent, r.center().y);
    if step.running {
        if reduce {
            ui.painter().circle_filled(ic_pos, 3.0, p.accent);
        } else {
            spinner(ui, ic_pos, 3.8, p.accent);
        }
    } else if step.is_error {
        paint_icon(ui.painter(), ic_pos, "fail", 11.5, p.danger);
    } else {
        paint_icon(
            ui.painter(),
            ic_pos,
            ToolKind::from_name(&step.name).icon(),
            12.0,
            p.text3,
        );
    }
    let dur = subagent_step_duration(step, sub_elapsed_ms, sub.status.is_active());
    if has_preview && !step.running {
        paint_chevron(
            ui.painter(),
            pos2(right_edge - 6.0, r.center().y),
            if expanded { 1.0 } else { 0.0 },
            p.text3,
        );
        right_edge -= 14.0;
    }
    if !dur.is_empty() {
        let dg = measure_text(ui.painter(), &dur, FontId::proportional(theme::FS_CAPTION));
        right_edge -= dg.size().x;
        galley_mid_y(ui.painter(), right_edge, r.center().y, dg, p.text3);
        right_edge -= 8.0;
    }
    let (verb, target) = subagent_step_parts(step);
    let text_x = r.left() + 22.0 + indent;
    let verb_color = if step.is_error {
        p.danger
    } else if step.running {
        p.ink
    } else {
        p.text2
    };
    let verb_font = if step.running {
        theme::medium(theme::FS_SMALL)
    } else {
        FontId::proportional(theme::FS_SMALL)
    };
    let vr = paint_elided(
        ui.painter(),
        pos2(text_x, r.center().y),
        verb,
        verb_font,
        verb_color,
        (right_edge - text_x).max(0.0),
    );
    if !target.is_empty() {
        let target_x = vr.right() + 6.0;
        let target_w = (right_edge - target_x).max(0.0);
        if target_w > 16.0 {
            paint_elided(
                ui.painter(),
                pos2(target_x, r.center().y),
                target,
                f_sm(),
                if step.is_error { p.danger } else { p.text3 },
                target_w,
            );
        }
    }
    if has_preview && (step.running || expanded) {
        let bar = if step.running {
            p.accent.gamma_multiply(0.6)
        } else {
            p.border_strong
        };
        let tc = if step.is_error { p.danger } else { p.text3 };
        paint_accent_callout(
            ui,
            22.0 + indent,
            (p.code_bg, p.border, bar),
            3.0,
            Margin::symmetric(8, 4),
            |ui| {
                wrap_label(
                    ui,
                    step.preview.trim(),
                    FontId::monospace(theme::MONO_SMALL),
                    tc,
                    false,
                );
            },
        );
    }
}

pub(super) fn paint_subagent_steps_list(
    ui: &mut Ui,
    id_salt: Id,
    sub: &SubagentInfo,
    sub_elapsed_ms: u64,
    p: &Palette,
    reduce: bool,
) {
    let items = group_subagent_steps(&sub.steps);
    ui.spacing_mut().item_spacing.y = 3.0;
    for item in items {
        match item {
            SubagentTimelineItem::Single(idx) => {
                paint_subagent_step_row(
                    ui,
                    id_salt.with(idx),
                    &sub.steps[idx],
                    sub,
                    sub_elapsed_ms,
                    0.0,
                    p,
                    reduce,
                );
            }
            SubagentTimelineItem::ExploreGroup {
                start,
                len,
                summary,
            } => {
                let gid = id_salt.with(("exp-grp", start));
                let open = temp_flag(ui, gid);
                let open_anim = anim(ui, gid.with("anim"), open);
                let (r, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click());
                let h = row_hover(ui, ui.painter(), r, &resp, theme::ROW_RADIUS, p);
                paint_chevron(
                    ui.painter(),
                    pos2(r.left() + 8.0, r.center().y),
                    open_anim,
                    p.text3.lerp_to_gamma(p.ink, h),
                );
                paint_elided(
                    ui.painter(),
                    pos2(r.left() + 22.0, r.center().y),
                    &format!("Explorou · {summary}"),
                    f_sm(),
                    p.text2.lerp_to_gamma(p.ink, h),
                    (r.width() - 28.0).max(0.0),
                );
                let tip = if open {
                    "Recolher passos de exploração"
                } else {
                    "Ver cada arquivo lido ou busca feita"
                };
                if hand(resp).on_hover_text(tip).clicked() {
                    set_temp(ui.ctx(), gid, !open);
                }
                if open {
                    let top = ui.cursor().top();
                    let mut bottom = top;
                    for idx in start..start + len {
                        paint_subagent_step_row(
                            ui,
                            id_salt.with(idx),
                            &sub.steps[idx],
                            sub,
                            sub_elapsed_ms,
                            14.0,
                            p,
                            reduce,
                        );
                        bottom = ui.cursor().top();
                    }
                    if bottom > top + 4.0 {
                        ui.painter().vline(
                            r.left() + 8.0,
                            (top + 2.0)..=(bottom - 4.0),
                            Stroke::new(1.0, p.border),
                        );
                    }
                }
            }
        }
    }
}

pub(super) fn paint_subagent_thinking(
    ui: &mut Ui,
    id_salt: Id,
    sub: &SubagentInfo,
    p: &Palette,
    reduce: bool,
) {
    let thought = sub.live_thinking.trim();
    if !sub.thinking && thought.is_empty() {
        return;
    }
    let open_id = id_salt.with("think-open");
    let expanded = temp_flag(ui, open_id);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        if sub.thinking && !reduce {
            spinner(ui, ir.center(), 3.6, p.accent);
        } else {
            paint_icon(ui.painter(), ir.center(), "spark", 12.0, p.text3);
        }
        if sub.thinking {
            shimmer(ui, "Pensando…", theme::FS_SMALL, p, reduce);
        } else {
            lbl(ui, "Raciocínio", theme::FS_SMALL, p.text3);
        }
        if !thought.is_empty()
            && text_link(
                ui,
                if expanded { "ocultar" } else { "ver tudo" },
                theme::FS_CAPTION,
                p,
            )
            .clicked()
        {
            set_temp(ui.ctx(), open_id, !expanded);
        }
    });
    if !thought.is_empty() {
        let body = if expanded {
            thought.to_string()
        } else {
            thinking_tail(thought, 240).0
        };
        let bar = if sub.thinking {
            p.accent.gamma_multiply(0.55)
        } else {
            p.border_strong
        };
        let tc = if sub.thinking { p.text2 } else { p.text3 };
        paint_accent_callout(
            ui,
            20.0,
            (p.surface, p.border, bar),
            4.0,
            Margin::symmetric(10, 6),
            |ui| {
                wrap_label(
                    ui,
                    &body,
                    FontId::proportional(theme::FS_SMALL),
                    tc,
                    expanded,
                );
            },
        );
    }
}

#[cfg(test)]
pub(super) fn subagent_meta(sub: &SubagentInfo) -> String {
    subagent_meta_with_elapsed(sub, sub.elapsed_ms)
}

pub(super) fn short_model_badge(model: &str) -> &str {
    let tail = model.rsplit('/').next().unwrap_or(model);
    tail.split(':').next().unwrap_or(tail)
}

pub(super) fn subagent_provider_name(provider: &str) -> &str {
    crate::accounts::by_key(provider)
        .map(|lp| crate::accounts::meta(lp).name)
        .unwrap_or_else(|| {
            if provider.eq_ignore_ascii_case("openai-compatible") {
                "OpenAI"
            } else if provider.eq_ignore_ascii_case("cline-pass") {
                "ClinePass"
            } else {
                provider
            }
        })
}

pub(super) fn subagent_is_cross_provider(
    sub: &SubagentInfo,
    parent_provider: Option<&str>,
) -> bool {
    let Some(sub_prov) = sub
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return false;
    };
    let Some(parent) = parent_provider.map(str::trim).filter(|p| !p.is_empty()) else {
        return false;
    };
    match (
        slim_cli::parse_provider_key(sub_prov),
        slim_cli::parse_provider_key(parent),
    ) {
        (Some(a), Some(b)) => a != b,
        _ => !sub_prov.eq_ignore_ascii_case(parent),
    }
}

pub(super) fn subagent_model_label(
    sub: &SubagentInfo,
    parent_provider: Option<&str>,
) -> Option<String> {
    let model = sub
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(short_model_badge)?;
    if subagent_is_cross_provider(sub, parent_provider)
        && let Some(prov) = sub.provider.as_deref().map(str::trim)
    {
        return Some(format!("{} / {model}", subagent_provider_name(prov)));
    }
    Some(model.to_string())
}

pub(super) fn subagent_cache_pct(sub: &SubagentInfo) -> Option<u8> {
    if sub.cache_read_tokens == 0 {
        return None;
    }
    let breakdown_denom = sub
        .uncached_input_tokens
        .saturating_add(sub.cache_write_tokens)
        .saturating_add(sub.cache_read_tokens);
    let denom = sub.input_tokens.max(breakdown_denom);
    (denom > 0)
        .then(|| ((u128::from(sub.cache_read_tokens) * 100) / u128::from(denom)).min(100) as u8)
}

pub(super) fn subagent_meta_with_elapsed(sub: &SubagentInfo, elapsed_ms: u64) -> String {
    if sub.status.is_active() || elapsed_ms >= 1000 {
        compact_secs(elapsed_ms / 1000)
    } else {
        let steps = sub.total_steps.max(sub.steps.len());
        plural(steps, "passo", "passos")
    }
}

#[cfg(test)]
pub(super) fn subagent_row_meta(sub: &SubagentInfo) -> String {
    subagent_row_meta_with_elapsed(sub, sub.elapsed_ms)
}

#[cfg(test)]
pub(super) fn subagent_row_meta_with_elapsed(sub: &SubagentInfo, elapsed_ms: u64) -> String {
    subagent_row_meta_for(sub, elapsed_ms, None)
}

pub(super) fn subagent_row_meta_for(
    sub: &SubagentInfo,
    elapsed_ms: u64,
    parent_provider: Option<&str>,
) -> String {
    let mut parts = vec![subagent_meta_with_elapsed(sub, elapsed_ms)];
    let total_tok = sub.input_tokens.saturating_add(sub.output_tokens);
    if total_tok > 0 {
        parts.push(compact_tokens_short(total_tok));
    }
    if let Some(pct) = subagent_cache_pct(sub) {
        parts.push(format!("{pct}% cache"));
    }
    if let Some(model_lbl) = subagent_model_label(sub, parent_provider) {
        parts.push(model_lbl);
    }
    if sub.worktree_path.is_some() {
        parts.push("wt".to_string());
    }
    parts.join(" · ")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct GroupCounts {
    pub(super) total: usize,
    pub(super) running: usize,
    pub(super) queued: usize,
    pub(super) paused: usize,
    pub(super) failed: usize,
}

pub(super) fn group_counts(list: &[SubagentInfo]) -> GroupCounts {
    let mut c = GroupCounts {
        total: list.len(),
        ..GroupCounts::default()
    };
    for s in list {
        match s.status {
            SubagentStatus::Running => c.running += 1,
            SubagentStatus::Queued => c.queued += 1,
            SubagentStatus::Paused => c.paused += 1,
            SubagentStatus::Failed => c.failed += 1,
            SubagentStatus::Completed | SubagentStatus::Cancelled => {}
        }
    }
    c
}

pub(super) fn group_summary(c: &GroupCounts) -> String {
    let mut parts = vec![plural(c.total, "subagente", "subagentes")];
    if c.running > 0 {
        parts.push(format!("{} rodando", c.running));
    }
    if c.queued > 0 {
        parts.push(format!("{} na fila", c.queued));
    }
    if c.paused > 0 {
        parts.push(plural(c.paused, "pausado", "pausados"));
    }
    if c.failed > 0 {
        parts.push(format!(
            "{} {}",
            c.failed,
            if c.failed == 1 { "falhou" } else { "falharam" }
        ));
    }
    parts.join(" · ")
}

pub(super) fn status_transition(
    ctx: &egui::Context,
    id: Id,
    cur: SubagentStatus,
) -> (SubagentStatus, f32) {
    let now = ctx.input(|i| i.time);
    match ctx.data(|d| d.get_temp::<(SubagentStatus, SubagentStatus, f64)>(id)) {
        Some((from, to, since)) if to == cur => (from, (now - since) as f32),
        Some((_, to, _)) => {
            set_temp(ctx, id, (to, cur, now));
            (to, 0.0)
        }
        None => {
            set_temp(ctx, id, (cur, cur, f64::NEG_INFINITY));
            (cur, f32::INFINITY)
        }
    }
}

pub(super) fn subagent_tone(status: SubagentStatus, settle: f32, p: &Palette) -> Color32 {
    match status {
        SubagentStatus::Completed => p.success.lerp_to_gamma(p.text3, settle),
        _ => subagent_status_style(status, p).0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubAct {
    Pause,
    Resume,
    Cancel,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sub_action_button(
    ui: &mut Ui,
    pt: &Painter,
    rect: Rect,
    id: Id,
    act: SubAct,
    alpha: f32,
    live: bool,
    p: &Palette,
) -> bool {
    let tip = match act {
        SubAct::Pause => "Pausar: congela antes do próximo passo, sem gastar tokens",
        SubAct::Resume => "Retomar",
        SubAct::Cancel => "Cancelar este subagente",
    };
    let resp = live.then(|| ui.interact(rect, id, Sense::click()));
    let h = anim(
        ui,
        id.with("hover"),
        resp.as_ref().is_some_and(|r| r.hovered()),
    );
    if h > 0.0 {
        rect_fill(
            pt,
            rect,
            theme::RADIUS_S,
            p.border.gamma_multiply(h * alpha),
        );
    }
    let hot = if act == SubAct::Cancel {
        p.danger
    } else {
        p.ink
    };
    let color = p.text2.lerp_to_gamma(hot, h).gamma_multiply(alpha);
    let c = rect.center();
    match act {
        SubAct::Pause => paint_pause_bars(pt, c, 3.5, color),
        SubAct::Resume => {
            pt.add(Shape::convex_polygon(
                vec![
                    c + Vec2::new(-2.5, -4.0),
                    c + Vec2::new(4.0, 0.0),
                    c + Vec2::new(-2.5, 4.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        SubAct::Cancel => paint_icon(pt, c, "✕", 10.5, color),
    }
    let Some(resp) = resp else { return false };
    ax_btn(&resp, tip);
    focus_ring(ui, &resp, rect, theme::RADIUS_S, p);
    resp.on_hover_text(tip).clicked()
}

pub(super) struct SubRowOut {
    pub(super) open: bool,
    pub(super) act: Option<SubAct>,
}

pub(super) fn sub_row(
    ui: &mut Ui,
    sid: u64,
    sub: &SubagentInfo,
    elapsed_ms: u64,
    selected: bool,
    parent_provider: Option<&str>,
    p: &Palette,
) -> SubRowOut {
    let key = Id::unique(("sub-row", sid, sub.id.as_str()));
    let reduce = motion(ui.ctx(), 1.0) <= 0.0;
    let born = swarm_panel::appear(ui, key.with("born"), theme::MOTION_PAGE);
    let err_line = (sub.status == SubagentStatus::Failed)
        .then(|| {
            sub.error
                .as_deref()
                .and_then(|e| e.lines().map(str::trim).find(|l| !l.is_empty()))
                .map(|l| elide_chars(l, 80))
        })
        .flatten();
    let line = subagent_now_line(sub).or(err_line.clone());
    let shown_line = match &line {
        Some(l) => {
            let changed = ui
                .data(|d| d.get_temp::<String>(key.with("line")))
                .as_deref()
                != Some(l.as_str());
            if changed {
                set_temp(ui.ctx(), key.with("line"), l.clone());
            }
            Some(l.clone())
        }
        None => ui.data(|d| d.get_temp::<String>(key.with("line"))),
    };
    let full_h = ease_to(
        ui.ctx(),
        key.with("h"),
        if line.is_some() {
            SUB_ROW_LIVE_H
        } else {
            SUB_ROW_H
        },
        theme::MOTION_PAGE,
    );
    let width = ui.available_width();
    let (alloc, _) = ui.allocate_exact_size(Vec2::new(width, full_h * born), Sense::hover());
    let resp = ui.interact(alloc, key, Sense::click());
    let row = Rect::from_min_size(alloc.min, Vec2::new(width, full_h));
    let mut pt = ui.painter_at(alloc);
    if born < 1.0 {
        pt.multiply_opacity(born);
    }
    let live = sub.status.is_active();
    let act_ids = [key.with("act-0"), key.with("act-1")];
    let act_focus = ui.memory(|m| act_ids.iter().any(|id| m.has_focus(*id)));
    let hot = ui.rect_contains_pointer(alloc) || resp.has_focus() || act_focus;
    let h = anim(ui, key.with("hover"), hot);
    let sel_t = anim(ui, key.with("sel"), selected);
    for (t, color) in [(sel_t, p.highlight), (h * (1.0 - sel_t), p.hover)] {
        if t > 0.0 {
            rect_fill(&pt, row, theme::ROW_RADIUS, color.gamma_multiply(t));
        }
    }
    let y1 = row.top() + SUB_ROW_H / 2.0;
    let icon_c = pos2(row.left() + SUB_ICON_X, y1);
    let (from, age) = status_transition(ui.ctx(), key.with("status"), sub.status);
    let blend = if reduce {
        1.0
    } else {
        egui::emath::easing::cubic_out((age / theme::MOTION_PAGE).clamp(0.0, 1.0))
    };
    let just_done = from.is_active() && sub.status == SubagentStatus::Completed && !reduce;
    let settle = if just_done {
        egui::emath::easing::cubic_in_out(((age - SUB_HOLD_S) / SUB_SETTLE_S).clamp(0.0, 1.0))
    } else {
        1.0
    };
    if blend < 1.0 || settle < 1.0 {
        ui.ctx().request_repaint();
    }
    if just_done && age < SUB_GLOW_S {
        let g = 1.0 - age / SUB_GLOW_S;
        pt.circle_filled(
            icon_c,
            6.0 + 3.0 * (1.0 - g),
            p.success.gamma_multiply(0.22 * g),
        );
    }
    if blend < 1.0 && from != sub.status {
        paint_status_glyph(
            ui,
            &pt,
            icon_c,
            from,
            subagent_tone(from, 1.0, p).gamma_multiply(1.0 - blend),
            false,
        );
    }
    paint_status_glyph(
        ui,
        &pt,
        icon_c,
        sub.status,
        subagent_tone(sub.status, settle, p).gamma_multiply(blend),
        true,
    );

    let act_t = anim(ui, key.with("act"), hot && live);
    let cancel_r = Rect::from_center_size(
        pos2(row.right() - 4.0 - SUB_ACT_BTN / 2.0, y1),
        Vec2::splat(SUB_ACT_BTN),
    );
    let toggle_r = cancel_r.translate(Vec2::new(-(SUB_ACT_BTN + 2.0), 0.0));
    let meta_g = measure_text(
        &pt,
        &subagent_row_meta_for(sub, elapsed_ms, parent_provider),
        FontId::proportional(theme::FS_CAPTION),
    );
    let meta_x = row.right() - 8.0 - meta_g.size().x;
    if act_t < 1.0 {
        galley_mid_y(&pt, meta_x, y1, meta_g, p.text3.gamma_multiply(1.0 - act_t));
    }
    let mut act = None;
    if act_t > 0.0 && live {
        let first = if sub.status == SubagentStatus::Paused {
            SubAct::Resume
        } else {
            SubAct::Pause
        };
        if sub_action_button(ui, &pt, toggle_r, act_ids[0], first, act_t, hot, p) {
            act = Some(first);
        }
        if sub_action_button(ui, &pt, cancel_r, act_ids[1], SubAct::Cancel, act_t, hot, p) {
            act = Some(SubAct::Cancel);
        }
    }
    let right = meta_x + (toggle_r.left() - meta_x).min(0.0) * act_t;
    let title_x = row.left() + SUB_TEXT_X;
    let (title_font, title_c) = if live || selected {
        (theme::medium(theme::FS_SMALL), p.ink)
    } else {
        (f_sm(), p.text2.lerp_to_gamma(p.ink, h))
    };
    paint_elided(
        &pt,
        pos2(title_x, y1),
        &sub.role,
        title_font,
        title_c,
        (right - title_x - 6.0).max(0.0),
    );

    let a2 = ((full_h - SUB_ROW_H) / (SUB_ROW_LIVE_H - SUB_ROW_H)).clamp(0.0, 1.0);
    if a2 > 0.0
        && let Some(text) = &shown_line
    {
        let y2 = row.top() + SUB_ROW_H + 4.0;
        let font = f_cap();
        let mut right2 = row.right() - 8.0;
        if let Some(q) = queue_note(sub) {
            let g = measure_text(&pt, &q, font.clone());
            right2 -= g.size().x;
            galley_mid_y(&pt, right2, y2, g, p.text3.gamma_multiply(a2));
            right2 -= 8.0;
        }
        let paused_t = anim(ui, key.with("paused"), sub.status == SubagentStatus::Paused);
        let c = if err_line.is_some() {
            p.danger.gamma_multiply(a2)
        } else {
            p.text3
                .lerp_to_gamma(p.warning, 0.75 * paused_t)
                .gamma_multiply(a2)
        };
        paint_elided(
            &pt,
            pos2(title_x, y2),
            text,
            font,
            c,
            (right2 - title_x).max(0.0),
        );
    }

    let (_, status_lbl) = subagent_status_style(sub.status, p);
    let queue = queue_note(sub)
        .map(|q| format!(" · {q}"))
        .unwrap_or_default();
    let spoken = match &line {
        Some(l) => format!(
            "Subagente {}, {}: {l}{queue}",
            sub.role,
            status_lbl.to_lowercase()
        ),
        None => format!("Subagente {}, {}", sub.role, status_lbl.to_lowercase()),
    };
    ax_sel(&resp, selected, &spoken);
    focus_ring(ui, &resp, row, theme::ROW_RADIUS, p);
    let open = hand(resp)
        .on_hover_ui(|ui| {
            ui.label(sub_row_tooltip(
                sub,
                elapsed_ms,
                line.as_deref(),
                status_lbl,
                &queue,
                parent_provider,
            ));
        })
        .clicked()
        && act.is_none();
    SubRowOut { open, act }
}

fn sub_row_tooltip(
    sub: &SubagentInfo,
    elapsed_ms: u64,
    line: Option<&str>,
    status_lbl: &str,
    queue: &str,
    parent_provider: Option<&str>,
) -> String {
    let activity = sub.activity.trim();
    let now = line.filter(|l| !l.is_empty()).unwrap_or(activity);
    let mut extras = Vec::new();
    extras.push(format!("ID: {}", sub.id));
    if sub.mode == slim_core::OperatingMode::ReadOnly {
        extras.push("Modo: Somente leitura".to_string());
    }
    if subagent_is_cross_provider(sub, parent_provider)
        && let Some(prov) = sub.provider.as_deref().map(str::trim)
    {
        extras.push(format!("Provedor: {}", subagent_provider_name(prov)));
    }
    if let Some(m) = sub.model.as_deref().filter(|m| !m.is_empty()) {
        extras.push(format!("Modelo: {m}"));
    }
    if sub.turns_used > 0 {
        if sub.max_turns > 0 && sub.max_turns < usize::MAX {
            extras.push(format!("Turnos: {}/{}", sub.turns_used, sub.max_turns));
        } else {
            extras.push(format!("Turnos: {}", sub.turns_used));
        }
    }
    if sub.input_tokens + sub.output_tokens > 0 {
        let mut cache_parts = Vec::new();
        if sub.cache_read_tokens > 0 {
            cache_parts.push(format!("{} leitura", int_br(sub.cache_read_tokens)));
        }
        if sub.cache_write_tokens > 0 {
            cache_parts.push(format!("{} escrita", int_br(sub.cache_write_tokens)));
        }
        let cache = if cache_parts.is_empty() {
            String::new()
        } else {
            format!(" (cache: {})", cache_parts.join(", "))
        };
        extras.push(format!(
            "Tokens: {} in / {} out{cache}",
            int_br(sub.input_tokens),
            int_br(sub.output_tokens)
        ));
    }
    if let Some(wt) = &sub.worktree_path {
        extras.push(format!("Worktree: {wt}"));
    }
    let err_str = sub
        .error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| format!("\nErro: {}", elide_chars(e, 180)))
        .unwrap_or_default();
    let extra_str = if extras.is_empty() {
        String::new()
    } else {
        format!("\n{}", extras.join(" · "))
    };
    let steps = sub.total_steps.max(sub.steps.len());
    format!(
        "{}\n{status_lbl}{}{queue}{}{err_str}\n{} · {}{extra_str}\nClique para acompanhar e controlar em tempo real",
        sub.role,
        if now.is_empty() || now == status_lbl {
            String::new()
        } else {
            format!(": {now}")
        },
        if !activity.is_empty() && activity != now && sub.status.is_active() {
            format!("\n{activity}")
        } else {
            String::new()
        },
        plural(steps, "passo", "passos"),
        fmt_secs(elapsed_ms / 1000),
    )
}

pub(super) fn subagents_summary(
    running: usize,
    paused: usize,
    total: usize,
    failed: usize,
) -> String {
    let ended = || plural(total, "subagente concluído", "subagentes concluídos");
    match (running, paused, failed) {
        (0, 0, 0) => ended(),
        (0, 0, _) => format!("{} · {}", ended(), plural(failed, "falhou", "falharam")),
        (0, _, _) => format!("{} em pausa", plural(paused, "subagente", "subagentes")),
        (_, 0, _) => plural(running, "subagente rodando", "subagentes rodando"),
        _ => format!(
            "{} rodando · {}",
            plural(running, "subagente", "subagentes"),
            plural(paused, "pausado", "pausados")
        ),
    }
}
