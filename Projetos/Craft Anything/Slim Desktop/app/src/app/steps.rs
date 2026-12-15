use super::*;

/// Calcula `(enter, flash)` de uma linha de ferramenta ou grupo a partir dos timestamps em ms.
pub(in crate::app) fn step_motion(
    now: u64,
    started_ms: u64,
    ended_ms: u64,
    running: bool,
    reduce: bool,
) -> (f32, f32) {
    let since = |at: u64| {
        if at > 0 {
            now.saturating_sub(at) as f32 / 1000.0
        } else {
            f32::MAX
        }
    };
    let enter = if reduce {
        1.0
    } else {
        egui::emath::easing::cubic_out((since(started_ms) / theme::MOTION_PAGE).min(1.0))
    };
    let flash = if reduce || running {
        0.0
    } else {
        1.0 - (since(ended_ms) / STEP_FLASH_S).min(1.0)
    };
    (enter, flash)
}

fn step_motion_tick(
    ui: &Ui,
    now: u64,
    started_ms: u64,
    ended_ms: u64,
    running: bool,
    reduce: bool,
) -> (f32, f32) {
    let m = step_motion(now, started_ms, ended_ms, running, reduce);
    if m.0 < 1.0 || m.1 > 0.0 {
        ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
    }
    m
}

/// Calcula `(enter, flash)` de um grupo (`SameFileEdit`, `Explore`, `Homogeneous`) usando o
/// primeiro `started_ms` não-zero e o maior `ended_ms` do grupo.
pub(in crate::app) fn group_motion(run: &[Msg], now: u64, reduce: bool) -> (f32, f32) {
    let mut first_start = u64::MAX;
    let mut last_end = 0u64;
    let mut running = false;
    for m in run {
        if let Msg::Tool {
            started_ms,
            ended_ms,
            output,
            ..
        } = m
        {
            if *started_ms > 0 {
                first_start = first_start.min(*started_ms);
            }
            last_end = last_end.max(*ended_ms);
            if output.is_none() {
                running = true;
            }
        }
    }
    let started = if first_start == u64::MAX {
        0
    } else {
        first_start
    };
    step_motion(now, started, last_end, running, reduce)
}

pub(in crate::app) fn diff_line_style(
    kind: workspace::DiffKind,
    p: &Palette,
) -> (Color32, &'static str, Color32, Color32) {
    use workspace::DiffKind;
    match kind {
        DiffKind::Add => (p.success.gamma_multiply(0.12), "+", p.ink, p.success),
        DiffKind::Del => (p.danger.gamma_multiply(0.12), "−", p.ink, p.danger),
        DiffKind::Hunk => (Color32::TRANSPARENT, "", p.text3, p.danger),
        DiffKind::Same => (Color32::TRANSPARENT, "", p.text2, p.danger),
    }
}

fn paint_left_bar(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    rect_fill(
        painter,
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.0, rect.top() + 2.0),
            egui::pos2(rect.left() + 3.0, rect.bottom() - 2.0),
        ),
        theme::RADIUS_XXS,
        color,
    );
}

fn arrow_open_change(ui: &Ui, resp: &egui::Response, open: bool) -> Option<bool> {
    if !resp.has_focus() {
        return None;
    }
    let (right, left) = ui.input_mut(|inp| {
        (
            inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight),
            inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft),
        )
    });
    if right && !open {
        Some(true)
    } else if left && open {
        Some(false)
    } else {
        None
    }
}

fn open_chevron(ui: &Ui, gid: Id, open: bool) -> f32 {
    ease_to(
        ui.ctx(),
        gid.with("chev"),
        if open { 1.0 } else { 0.0 },
        theme::MOTION_MOVE,
    )
}

fn toggle_collapsible_row(
    ui: &Ui,
    resp: &egui::Response,
    gid: Id,
    open_g: bool,
    allow_click: bool,
    tip: &str,
) -> bool {
    let clicked = resp.clone().on_hover_text(tip).clicked() && allow_click;
    let next = if clicked {
        Some(!open_g)
    } else {
        arrow_open_change(ui, resp, open_g)
    };
    if let Some(next_open) = next {
        set_temp(ui.ctx(), gid, next_open);
        let _ = open_chevron(ui, gid, next_open);
        return next_open;
    }
    open_g
}

fn fix_error_link(ui: &mut Ui, p: &Palette, target: &str, output: Option<&str>) {
    if text_link(ui, "Pedir para corrigir", theme::FS_SMALL, p)
        .on_hover_text("Manda a saída do erro ao agente e pede a correção")
        .clicked()
    {
        let ask = fix_request_text(target, output.unwrap_or(""));
        set_temp(ui.ctx(), fix_request_id(), ask);
    }
}

struct ToolStepCtx<'a> {
    sid: u64,
    start: usize,
    work_id: Id,
    steps: &'a [Msg],
    hidden_mask: &'a [bool],
    now: u64,
    active: bool,
    idle: bool,
    reduce: bool,
    turn_recovered: bool,
    ruler: bool,
    max_ms: u64,
    durs: &'a [u64],
    tail: &'a [String],
    live_subagents: &'a [crate::slim::SubagentInfo],
    live_subagents_captured_at: Option<Instant>,
    last_tool: Option<usize>,
    den: theme::ChatDensity,
    p: Palette,
    find_hits: &'a [usize],
    find_focus_hit: Option<usize>,
    find_scroll_hit: bool,
    copied: &'a mut bool,
    open_diff: &'a mut Option<String>,
    job_out: &'a mut Option<String>,
}

fn paint_step_find_mark(
    ui: &Ui,
    r: egui::Rect,
    is_hit: bool,
    focused: bool,
    scroll_hit: bool,
    p: &Palette,
) {
    if !is_hit {
        return;
    }
    let bar = egui::Rect::from_min_max(
        egui::pos2(r.left() + 1.0, r.top() + 3.0),
        egui::pos2(r.left() + 3.5, r.bottom() - 3.0),
    );
    rect_fill(
        ui.painter(),
        bar,
        theme::RADIUS_XXS,
        if focused { p.ink } else { p.border_strong },
    );
    if focused && scroll_hit {
        ui.scroll_to_rect(r.expand(6.0), Some(Align::Center));
    }
}

impl ToolStepCtx<'_> {
    fn share_of(&self, dur: u64) -> f32 {
        if self.ruler {
            dur as f32 / self.max_ms as f32
        } else {
            0.0
        }
    }

    fn emit_plain(&mut self, ui: &mut Ui, k: usize, is_error: bool, text: &str) {
        self.emit_output(
            ui,
            k,
            OutputSpec {
                label: Some(if is_error { "Erro" } else { "Saída" }),
                text,
                lang: None,
                copy_text: text,
                action: None,
            },
        );
    }

    fn emit_output(&mut self, ui: &mut Ui, k: usize, spec: OutputSpec<'_>) -> bool {
        let (c, act) = tool_output_box(
            ui,
            &self.p,
            Id::unique(("saida", self.sid, self.start + k)),
            spec,
        );
        *self.copied |= c;
        act
    }
}

impl App {
    fn render_group_children(
        &mut self,
        ui: &mut Ui,
        ctx: &mut ToolStepCtx<'_>,
        gid: Id,
        open_g: bool,
        row_rect: egui::Rect,
        range: std::ops::Range<usize>,
    ) -> Option<f32> {
        let g_left = row_rect.left() + 6.0;
        let g_top = row_rect.bottom() - 2.0;
        let before = ui.cursor().top();
        eased_collapse(ui, gid.with("altura"), open_g, |ui| {
            let mut g_bot = g_top;
            for child_k in range {
                if !ctx.hidden_mask[child_k]
                    && let Some(child_rect) = self.render_tool_step(ui, ctx, child_k, 16.0)
                {
                    g_bot = child_rect.center().y;
                }
            }
            if g_bot > g_top {
                ui.painter()
                    .vline(g_left, g_top..=g_bot, Stroke::new(1.0, ctx.p.border));
            }
        });
        let after = ui.cursor().top();
        (after > before + 2.0).then(|| {
            (after - ui.spacing().item_spacing.y - ctx.den.tool_row_h * 0.5)
                .max(row_rect.center().y)
        })
    }

    fn sum_group_facts(
        &mut self,
        sid: u64,
        start: usize,
        steps: &[Msg],
        range: std::ops::Range<usize>,
        collect_lines: bool,
    ) -> (Option<(usize, usize)>, Vec<String>) {
        let mut stats: Option<(usize, usize)> = None;
        let mut lines = Vec::new();
        for j in range {
            if let Msg::Tool { name, input, .. } = &steps[j] {
                let f = self.facts(sid, start + j, name, input);
                if collect_lines {
                    lines.push(f.summary.clone());
                }
                if let Some((a, d)) = f.stats {
                    let (sa, sd) = stats.unwrap_or((0, 0));
                    stats = Some((sa + a, sd + d));
                }
            } else if collect_lines {
                lines.push(String::new());
            }
        }
        (stats, lines)
    }

    fn render_smart_group(
        &mut self,
        ui: &mut Ui,
        ctx: &mut ToolStepCtx<'_>,
        k: usize,
        grp: &SmartGroup,
        guide_end: &mut f32,
    ) -> usize {
        let (sid, start, id, p, den) = (ctx.sid, ctx.start, ctx.work_id, ctx.p, ctx.den);

        if let SmartGroup::CodeMode { children } = grp {
            let child_range = (k + 1)..(k + 1 + *children);
            let child_slice = &ctx.steps[child_range.clone()];
            let gid = id.with(("cm-grp", k));
            let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or_else(|| {
                child_slice.iter().any(|cm| {
                    matches!(
                        cm,
                        Msg::Tool { name, is_error, output, .. }
                        if *is_error || output.is_none() || matches!(ToolKind::from_name(name), ToolKind::Edit | ToolKind::Shell)
                    )
                })
            });
            let open_anim = open_chevron(ui, gid, open_g);
            let script_id = ui.make_persistent_id(("tool", sid, start + k));
            let mut script_st = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                script_id,
                false,
            );
            let Msg::Tool {
                input,
                output,
                is_error,
                started_ms,
                ended_ms,
                ..
            } = &ctx.steps[k]
            else {
                unreachable!()
            };
            let running = output.is_none() && ctx.active;
            let took = step_took(*started_ms, if running { ctx.now } else { *ended_ms });
            let sum_key = (
                *children,
                child_slice
                    .iter()
                    .map(|cm| match cm {
                        Msg::Tool { name, input, .. } => name.len() + input.len(),
                        _ => 0,
                    })
                    .sum::<usize>(),
                output.as_deref().map_or(0, str::len),
                *is_error,
            );
            let (target, stats, note) = if let Some((k_prev, t, s, n)) =
                self.codemode_summaries.get(&(sid, start + k))
                && *k_prev == sum_key
            {
                (t.clone(), *s, n.clone())
            } else {
                let (stats, child_sums) =
                    self.sum_group_facts(sid, start, ctx.steps, child_range.clone(), true);
                let target = codemode_summary(child_slice, |j, _, _| {
                    child_sums.get(j).cloned().unwrap_or_default()
                });
                let note = match output {
                    Some(o) if !*is_error => program_note(o).filter(|nt| {
                        let t = nt.trim();
                        !is_trivial_edit_output(t) && !t.starts_with('{') && !t.starts_with('[')
                    }),
                    _ => None,
                };
                if self.codemode_summaries.len() > 256 {
                    self.codemode_summaries.clear();
                }
                self.codemode_summaries.insert(
                    (sid, start + k),
                    (sum_key, target.clone(), stats, note.clone()),
                );
                (target, stats, note)
            };
            let recovered = *is_error && step_is_recovered(ctx.steps, k, ctx.turn_recovered);
            let (enter, flash) =
                step_motion_tick(ui, ctx.now, *started_ms, *ended_ms, running, ctx.reduce);
            let d = ctx.durs[k];
            let row = tool_row(
                ui,
                &p,
                StepRow {
                    glyph: "code",
                    verb: if running { "Executando" } else { "Programa" },
                    target: &target,
                    prose: true,
                    error: *is_error,
                    recovered,
                    running,
                    took: &took,
                    stats: if open_g { None } else { stats },
                    enter,
                    flash,
                    note: note.as_deref(),
                    share: ctx.share_of(d),
                    slow: ctx.ruler && d == ctx.max_ms,
                    row_h: den.tool_row_h,
                    chevron: Some(open_anim),
                    ..StepRow::PLAIN
                },
            )
            .resp;
            let row_rect = row.rect;
            *guide_end = row_rect.center().y;
            let tip = if open_g {
                "Clique para recolher os passos · Alt+clique para ver o script JS"
            } else {
                "Clique para ver os passos executados · Alt+clique para ver o script JS"
            };
            let alt = ui.input(|i| i.modifiers.alt);
            if alt && row.clone().on_hover_text(tip).clicked() {
                script_st.toggle(ui);
            }
            let next_open = toggle_collapsible_row(ui, &row, gid, open_g, !alt, tip);
            script_st.store(ui.ctx());
            eased_collapse(ui, script_id.with("corpo"), script_st.is_open(), |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(STEP_ICON_X);
                    ui.vertical(|ui| {
                        *ctx.copied |= codemode_box(
                            ui,
                            &p,
                            (
                                Id::unique(("cm-in", sid, start + k)),
                                Id::unique(("saida", sid, start + k)),
                            ),
                            input,
                            codemode_result(output.as_deref(), *is_error),
                        );
                    });
                });
            });
            if let Some(g) =
                self.render_group_children(ui, ctx, gid, next_open, row_rect, child_range)
            {
                *guide_end = g;
            }
            return k + 1 + *children;
        }

        let (len, glyph, verb, target, prose, open_file, stats, lines, default_tip) = match grp {
            SmartGroup::SameFileEdit { len, file } => {
                let (stats, _) = self.sum_group_facts(sid, start, ctx.steps, k..k + *len, false);
                let tip = (
                    "Clique para juntar as edições",
                    "Clique para ver cada edição",
                );
                (
                    *len,
                    "✏",
                    "Editou",
                    format!("{file} ({len}×)"),
                    false,
                    Some(file.as_str()),
                    stats,
                    Vec::new(),
                    tip,
                )
            }
            SmartGroup::Explore {
                len,
                reads,
                searches,
                analyses,
            } => {
                let (_, lines) = self.sum_group_facts(sid, start, ctx.steps, k..k + *len, true);
                let (glyph, verb, target) = if *searches == 0 && *analyses == 0 {
                    ("📄", "Leu", plural(*reads, "arquivo", "arquivos"))
                } else if *reads == 0 && *analyses == 0 {
                    ("⌕", "Buscou", ToolKind::Search.noun(*searches))
                } else if *reads == 0 && *searches == 0 {
                    ("⌕", "Analisou", ToolKind::CodeIntel.noun(*analyses))
                } else {
                    let mut parts = Vec::new();
                    if *reads > 0 {
                        parts.push(plural(*reads, "arquivo", "arquivos"));
                    }
                    if *searches > 0 {
                        parts.push(plural(*searches, "busca", "buscas"));
                    }
                    if *analyses > 0 {
                        parts.push(plural(*analyses, "análise", "análises"));
                    }
                    ("⌕", "Explorou", parts.join(", "))
                };
                (
                    *len,
                    glyph,
                    verb,
                    target,
                    true,
                    None,
                    None,
                    lines,
                    ("Clique para juntar de novo", "Clique para ver cada passo"),
                )
            }
            SmartGroup::Homogeneous { len } => {
                let (kind, raw_name) = match &ctx.steps[k] {
                    Msg::Tool { name, .. } => (ToolKind::from_name(name), name.as_str()),
                    _ => (ToolKind::Other, ""),
                };
                let (stats, lines) = self.sum_group_facts(sid, start, ctx.steps, k..k + *len, true);
                let verb = if kind == ToolKind::CodeMode {
                    "Executou"
                } else {
                    kind.verb().unwrap_or(raw_name)
                };
                (
                    *len,
                    kind.icon(),
                    verb,
                    kind.noun(*len),
                    true,
                    None,
                    stats,
                    lines,
                    ("Clique para juntar de novo", "Clique para ver cada passo"),
                )
            }
            SmartGroup::CodeMode { .. } => unreachable!(),
        };

        let gid = id.with(("grupo", k));
        let group_focus = ctx
            .find_focus_hit
            .is_some_and(|h| (ctx.start + k..ctx.start + k + len).contains(&h));
        let group_hit =
            (k..k + len).any(|idx| ctx.find_hits.binary_search(&(ctx.start + idx)).is_ok());
        let open_g = temp_flag(ui, gid) || group_focus;
        let open_anim = open_chevron(ui, gid, open_g);
        let run = &ctx.steps[k..k + len];
        let (enter, flash) = group_motion(run, ctx.now, ctx.reduce);
        if enter < 1.0 || flash > 0.0 {
            ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
        }
        let total: u64 = ctx.durs[k..k + len].iter().sum();
        let took = if total >= 1000 {
            fmt_ms(total)
        } else {
            String::new()
        };
        let row_out = tool_row(
            ui,
            &p,
            StepRow {
                glyph,
                verb,
                target: &target,
                prose,
                took: &took,
                stats,
                enter,
                flash,
                share: ctx.share_of(total),
                row_h: den.tool_row_h,
                chevron: Some(open_anim),
                open_file,
                ..StepRow::PLAIN
            },
        );
        let row = row_out.resp;
        let row_rect = row.rect;
        paint_step_find_mark(
            ui,
            row_rect,
            group_hit && !open_g,
            group_focus && !open_g,
            group_focus && !open_g && ctx.find_scroll_hit,
            &p,
        );
        *guide_end = row_rect.center().y;
        let tip = if lines.is_empty() {
            if open_g { default_tip.0 } else { default_tip.1 }.to_string()
        } else if row.hovered() {
            format!(
                "{}\n\n{}",
                lines.join("\n"),
                if open_g { default_tip.0 } else { default_tip.1 }
            )
        } else {
            String::new()
        };
        let next_open = toggle_collapsible_row(ui, &row, gid, open_g, !row_out.opened_file, &tip);
        if let Some(g) = self.render_group_children(ui, ctx, gid, next_open, row_rect, k..(k + len))
        {
            *guide_end = g;
        }
        k + len
    }

    fn render_tool_step(
        &mut self,
        ui: &mut Ui,
        ctx: &mut ToolStepCtx<'_>,
        k: usize,
        row_indent: f32,
    ) -> Option<egui::Rect> {
        let Msg::Tool {
            id,
            name,
            input,
            output,
            is_error,
            started_ms,
            ended_ms,
            ..
        } = &ctx.steps[k]
        else {
            return None;
        };
        let (sid, start, p) = (ctx.sid, ctx.start, ctx.p);
        let abs_idx = start + k;
        let step_is_hit = ctx.find_hits.binary_search(&abs_idx).is_ok();
        let step_focus = ctx.find_focus_hit == Some(abs_idx);
        let kind = ToolKind::from_name(name);
        let tid = ui.make_persistent_id(("tool", sid, abs_idx));
        let mut st =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), tid, false);
        let effective_open = st.is_open() || step_focus;
        let running = output.is_none() && ctx.active;
        let took = step_took(*started_ms, if running { ctx.now } else { *ended_ms });
        let facts = self.facts(sid, start + k, name, input);
        let todos = &facts.todos;
        let is_cm = kind == ToolKind::CodeMode;
        let is_sub = kind == ToolKind::Subagent;
        let matched_sub = is_sub
            .then(|| {
                subagents::match_tool_subagent_cached(
                    id,
                    facts.subagent.as_ref(),
                    output.as_deref(),
                    ctx.live_subagents,
                )
            })
            .flatten();
        let sub_label = is_sub
            .then(|| {
                facts
                    .subagent
                    .as_ref()
                    .and_then(|m| subagents::subagent_tool_label_from_meta(name, m, running))
            })
            .flatten();
        let cm_label = is_cm.then(|| codemode_script_label(input)).flatten();
        let mut target = match (todos, &cm_label, &sub_label) {
            (Some(items), _, _) => format!(
                "{} de {} feitas",
                items.iter().filter(|(_, s)| *s == TodoState::Done).count(),
                items.len()
            ),
            (None, Some(lbl), _) => lbl.clone(),
            (None, None, Some((_, lbl))) => lbl.clone(),
            (None, None, None) => elide_chars(&facts.summary, 80),
        };
        let disp_verb: &str = if let Some((v, _)) = &sub_label {
            v
        } else if is_cm {
            if running { "Executando" } else { "Programa" }
        } else if running {
            kind.running_verb().unwrap_or(name)
        } else {
            kind.verb().unwrap_or(name)
        };
        if running && !target.is_empty() {
            target.push('…');
        }
        let (enter, flash) =
            step_motion_tick(ui, ctx.now, *started_ms, *ended_ms, running, ctx.reduce);
        let note = match output {
            _ if is_sub => matched_sub
                .map(subagents::subagent_inline_note)
                .filter(|s| !s.is_empty()),
            Some(o) if !*is_error && kind == ToolKind::Search => search_hits(o).map(|n| {
                if n == 0 {
                    "nada encontrado".to_string()
                } else {
                    plural(n, "resultado", "resultados")
                }
            }),
            Some(o) if !*is_error && is_cm => program_note(o),
            _ => None,
        };
        let d = ctx.durs[k];
        let recovered = *is_error && step_is_recovered(ctx.steps, k, ctx.turn_recovered);
        let quick_open = matches!(kind, ToolKind::Read | ToolKind::Edit)
            .then(|| facts.files.first().map(String::as_str))
            .flatten();
        let row_out = tool_row(
            ui,
            &p,
            StepRow {
                glyph: kind.icon(),
                verb: disp_verb,
                target: &target,
                prose: todos.is_some() || cm_label.is_some(),
                error: *is_error,
                recovered,
                running,
                took: &took,
                stats: facts.stats,
                enter,
                flash,
                indent: row_indent,
                note: note.as_deref(),
                share: ctx.share_of(d),
                slow: ctx.ruler && d == ctx.max_ms,
                row_h: ctx.den.tool_row_h,
                chevron: None,
                open_file: quick_open,
            },
        );
        let row = row_out.resp;
        let row_rect = row.rect;
        paint_step_find_mark(
            ui,
            row_rect,
            step_is_hit,
            step_focus,
            ctx.find_scroll_hit,
            &p,
        );
        if let Some(next) = arrow_open_change(ui, &row, effective_open) {
            st.set_open(next);
        }
        let tip = if row.hovered() && *started_ms > 0 {
            format!(
                "{name} · começou {}",
                when_label(*started_ms, ctx.now, store::local_offset_s())
            )
        } else {
            name.clone()
        };
        if !row_out.opened_file && row.on_hover_text(tip).clicked() {
            st.toggle(ui);
        }
        st.store(ui.ctx());
        if running && Some(k) == ctx.last_tool && !ctx.tail.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(STEP_ICON_X + row_indent);
                let fr = card(
                    ui,
                    p.code_bg,
                    p.border,
                    theme::BLOCK_RADIUS,
                    Margin::symmetric(8, 4),
                    |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 1.0;
                        for line in ctx.tail {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line)
                                        .font(FontId::monospace(theme::MONO_SMALL))
                                        .color(p.text3),
                                )
                                .truncate(),
                            );
                        }
                    },
                )
                .response
                .rect;
                ui.painter().vline(
                    fr.left() + 1.5,
                    (fr.top() + 3.0)..=(fr.bottom() - 3.0),
                    Stroke::new(2.0, p.border_strong),
                );
            });
        }
        if *is_error
            && let Some((code, why)) = output
                .as_deref()
                .map(|o| step_failure(name, o))
                .filter(|(c, w)| c.is_some() || w.is_some())
        {
            let tone = if recovered { p.warning } else { p.danger };
            ui.horizontal(|ui| {
                ui.add_space(STEP_TEXT_X + row_indent);
                let strip_fill = p
                    .surface
                    .lerp_to_gamma(tone, if p.dark { 0.08 } else { 0.05 });
                let strip_r = card(
                    ui,
                    strip_fill,
                    p.border.lerp_to_gamma(tone, 0.25),
                    theme::RADIUS_S,
                    Margin::symmetric(8, 4),
                    |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                            if let Some(code) = &code {
                                let code_lbl = crate::fmt::format_exit_code(code);
                                status_pill_ui(ui, &p, &code_lbl, tone);
                            }
                            let fix = ctx.idle && !recovered;
                            if let Some(why) = &why {
                                ui.scope(|ui| {
                                    if fix {
                                        ui.set_max_width((ui.available_width() - 135.0).max(40.0));
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(why)
                                                .font(FontId::monospace(theme::MONO_SMALL))
                                                .color(if recovered { p.text3 } else { p.text2 }),
                                        )
                                        .truncate(),
                                    );
                                });
                            }
                            if fix {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    fix_error_link(ui, &p, &target, output.as_deref());
                                });
                            }
                        });
                    },
                )
                .response
                .rect;
                paint_left_bar(ui.painter(), strip_r, tone);
            });
        }
        eased_collapse(ui, tid.with("corpo"), effective_open, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(STEP_ICON_X + row_indent);
                ui.vertical(|ui| {
                    if let Some(items) = todos {
                        todo_list(ui, &p, items);
                    } else if let Some(lines) =
                        facts.diff.get_or_init(|| edit_diff(name, input)).as_deref()
                    {
                        let file_ref = facts.files.first().map(String::as_str);
                        let scope = format!("step:{sid}:{}", start + k);
                        if inline_diff(
                            ui,
                            &p,
                            Id::unique(("diff-passo", sid, start + k)),
                            lines,
                            file_ref,
                            facts.stats,
                            Some((&mut self.review, sid, scope.as_str())),
                        ) && let Some(f) = facts.files.first()
                        {
                            *ctx.open_diff = Some(f.clone());
                        }
                        if let Some(o) = output
                            && !o.trim().is_empty()
                            && (*is_error || !is_trivial_edit_output(o))
                        {
                            ui.add_space(theme::SPACE_XS);
                            ctx.emit_plain(ui, k, *is_error, o);
                        }
                    } else if kind == ToolKind::Shell
                        && let Some((cmd, cwd)) = shell_input_parts(input)
                    {
                        let out_clean = output
                            .as_deref()
                            .map(str::trim_end)
                            .filter(|o| !o.is_empty());
                        let body = match out_clean {
                            Some(o) => format!("$ {cmd}\n{o}"),
                            None => format!("$ {cmd}"),
                        };
                        let lbl = match &cwd {
                            Some(d) => format!("Terminal · {d}"),
                            None => "Terminal".to_string(),
                        };
                        if ctx.emit_output(
                            ui,
                            k,
                            OutputSpec {
                                label: Some(&lbl),
                                text: &body,
                                lang: None,
                                copy_text: out_clean.unwrap_or(&cmd),
                                action: Some((">_", "Terminal")),
                            },
                        ) {
                            set_temp(ui.ctx(), terminal_request_id(), cmd);
                        }
                    } else if kind == ToolKind::Read
                        && let Some((path, range)) = read_input_parts(input)
                    {
                        let lbl = match &range {
                            Some(r) => format!("{path} ({r})"),
                            None => path.clone(),
                        };
                        let lang = path_lang(Path::new(&path));
                        if let Some(o) = output
                            && !o.trim().is_empty()
                        {
                            if ctx.emit_output(
                                ui,
                                k,
                                OutputSpec {
                                    label: Some(&lbl),
                                    text: o,
                                    lang: (!lang.is_empty()).then_some(lang),
                                    copy_text: o,
                                    action: Some(("↗", "Abrir")),
                                },
                            ) {
                                set_temp(ui.ctx(), file_request_id(), path);
                            }
                        } else {
                            tool_input_view(ui, input, &p);
                        }
                    } else if is_cm {
                        *ctx.copied |= codemode_box(
                            ui,
                            &p,
                            (
                                Id::unique(("cm-in", sid, start + k)),
                                Id::unique(("saida", sid, start + k)),
                            ),
                            input,
                            codemode_result(output.as_deref(), *is_error),
                        );
                    } else if is_sub {
                        self.inline_subagent_step_body(
                            ui,
                            sid,
                            Id::unique(("sub-inline", sid, start + k)),
                            matched_sub,
                            ctx.live_subagents_captured_at,
                            facts.subagent.as_ref(),
                            name,
                            input,
                            output.as_deref(),
                            *is_error,
                        );
                    } else {
                        tool_input_view(ui, input, &p);
                        if let Some(o) = output
                            && !o.trim().is_empty()
                        {
                            ui.add_space(theme::SPACE_XS);
                            ctx.emit_plain(ui, k, *is_error, o);
                        }
                    }
                    if *is_error && recovered && ctx.idle {
                        ui.add_space(theme::SPACE_XXS);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            fix_error_link(ui, &p, &target, output.as_deref());
                        });
                    }
                });
            });
        });
        Some(row_rect)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_thinking_step(
        ui: &mut Ui,
        p: &Palette,
        den: theme::ChatDensity,
        sid: u64,
        start: usize,
        k: usize,
        steps: &[Msg],
        text: &str,
        at_ms: u64,
        live_thinking: bool,
        now: u64,
        reduce: bool,
        find_match: Option<(bool, bool)>,
        guide_end: &mut f32,
        think_stream: &mut Option<super::ThinkStreamMdState>,
    ) {
        let streaming_now = live_thinking;
        let next = steps.get(k + 1).and_then(|m| match m {
            Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
            Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
            _ => None,
        });
        let (live_t, took) = match next {
            Some(b) => (false, step_took(at_ms, b)),
            None if streaming_now => (true, step_took(at_ms, now)),
            None => (false, String::new()),
        };
        let more_id = ui.make_persistent_id(("pensou", sid, start + k));
        let (is_hit, focus_scroll) = find_match.unwrap_or((false, false));
        let focus_here = find_match.is_some() && is_hit && focus_scroll;
        let open = temp_flag(ui, more_id) || focus_here;
        let trimmed = text.trim();
        let mut render_md = |ui: &mut Ui, wrap_w: f32, bar_color: Color32| {
            let think_pal = Palette { ink: p.text2, ..*p };
            let think_md = MdStyle::of(&den, theme::FS_SMALL, theme::PROSE_LINE);
            let r = egui::Frame::NONE
                .inner_margin(Margin {
                    left: 10,
                    right: 0,
                    top: 1,
                    bottom: 1,
                })
                .show(ui, |ui| {
                    ui.set_width((wrap_w - 10.0).max(60.0));
                    if streaming_now {
                        let state = sync_think_stream_md(think_stream, sid, start + k, trimmed);
                        if !state.stable_blocks.is_empty() {
                            markdown_lite_blocks_styled(
                                ui,
                                &state.stable_blocks,
                                &think_pal,
                                0,
                                state.tail_blocks.first(),
                                MdStyle {
                                    partial: !state.tail_blocks.is_empty(),
                                    ..think_md
                                },
                            );
                        }
                        if !state.tail_blocks.is_empty() {
                            markdown_lite_blocks_styled(
                                ui,
                                &state.tail_blocks,
                                &think_pal,
                                state.stable_blocks.len(),
                                None,
                                MdStyle {
                                    streaming: true,
                                    ..think_md
                                },
                            );
                        }
                    } else {
                        if think_stream
                            .as_ref()
                            .is_some_and(|s| s.sid == sid && s.msg_idx == start + k)
                        {
                            *think_stream = None;
                        }
                        type ThinkMdCache = HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>;
                        std::thread_local! {
                            static THINK_MD: std::cell::RefCell<ThinkMdCache> =
                                std::cell::RefCell::new(HashMap::new());
                        }
                        THINK_MD.with(|cache| {
                            let mut map = cache.borrow_mut();
                            if map.len() >= 64 {
                                map.clear();
                            }
                            markdown_lite_cached_styled(
                                ui, trimmed, &think_pal, &mut map, think_md,
                            );
                        });
                    }
                })
                .response
                .rect;
            paint_left_bar(ui.painter(), r, bar_color);
        };

        if !streaming_now {
            let body_id = more_id.with("altura");
            let was_live = ui
                .data_mut(|d| d.remove_temp::<bool>(more_id.with("was-live")))
                .unwrap_or(false);
            if was_live && !reduce {
                let live_h = ui
                    .data(|d| d.get_temp::<f32>(more_id.with("altura-vivo").with("medida")))
                    .unwrap_or(0.0);
                if live_h > 0.5 {
                    let now_t = ui.input(|i| i.time);
                    set_temp(ui.ctx(), body_id.with("medida"), live_h);
                    set_temp(ui.ctx(), body_id, (live_h, 0.0_f32, now_t));
                }
            }
            let open_anim = open_chevron(ui, more_id, open);
            let row = tool_row(
                ui,
                p,
                StepRow {
                    glyph: "spark",
                    verb: "Pensou",
                    took: &took,
                    row_h: den.tool_row_h,
                    chevron: Some(open_anim),
                    ..StepRow::PLAIN
                },
            )
            .resp;
            paint_step_find_mark(ui, row.rect, is_hit, focus_here, focus_scroll, p);
            *guide_end = row.rect.center().y;
            let tip = if open {
                "Recolher o raciocínio"
            } else {
                "Mostrar o raciocínio"
            };
            let next_open = toggle_collapsible_row(ui, &row, more_id, open, true, tip);
            eased_collapse(ui, body_id, next_open && !trimmed.is_empty(), |ui| {
                ui.add_space(theme::SPACE_XXS);
                ui.horizontal(|ui| {
                    ui.add_space(theme::SPACE_L);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let wrap_w = (ui.available_width() - 10.0).max(80.0);
                        render_md(ui, wrap_w, p.border_strong.gamma_multiply(0.75));
                        if text_link(ui, "Mostrar menos", theme::FS_CAPTION, p).clicked() {
                            set_temp(ui.ctx(), more_id, false);
                        }
                    });
                });
                ui.add_space(theme::SPACE_XS);
            });
            return;
        }

        set_temp(ui.ctx(), more_id.with("was-live"), true);
        let cap = FontId::proportional(theme::FS_CAPTION);
        let took_w = match (took.is_empty(), live_t) {
            (true, _) => 0.0,
            (false, true) => tabular_width(ui.painter(), &took, &cap),
            (false, false) => plain_width(ui.painter(), &took, cap.clone()),
        };
        let right = ui.cursor().left() + ui.available_width();
        let bar_alpha = if reduce {
            0.55
        } else {
            let wave = 0.5 + 0.5 * (ui.input(|i| i.time) as f32 * 2.6).sin();
            0.35 + 0.45 * wave
        };
        let bar_color = p.accent.gamma_multiply(bar_alpha);

        ui.add_space(theme::SPACE_XS);
        let hdr = ui.horizontal(|ui| {
            ui.add_space(STEP_ICON_X - 6.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            let (sr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            spinner(ui, sr.center(), 4.0, p.accent);
            shimmer(ui, "Pensando…", theme::FS_SMALL, p, reduce);
            if !trimmed.is_empty()
                && text_link(
                    ui,
                    if open { "Ocultar" } else { "Ver tudo" },
                    theme::FS_CAPTION,
                    p,
                )
                .clicked()
            {
                set_temp(ui.ctx(), more_id, !open);
            }
        });
        let hdr_cy = hdr.response.rect.center().y;
        if took_w > 0.0 {
            let pos = egui::pos2(right - 10.0 - took_w, hdr_cy);
            if live_t {
                paint_tabular(ui.painter(), pos, &took, &cap, p.text3);
            } else {
                ui.painter()
                    .text(pos, egui::Align2::LEFT_CENTER, &took, cap, p.text3);
            }
        }
        *guide_end = hdr_cy;

        if !trimmed.is_empty() {
            eased_height(ui, more_id.with("altura-vivo"), |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.add_space(theme::SPACE_L);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let wrap_w = (ui.available_width() - 10.0).max(80.0);
                        if open {
                            render_md(ui, wrap_w, bar_color);
                            if text_link(ui, "Mostrar menos", theme::FS_CAPTION, p).clicked() {
                                set_temp(ui.ctx(), more_id, false);
                            }
                        } else {
                            let (preview, _) = thinking_tail(trimmed, 240);
                            let r = egui::Frame::NONE
                                .inner_margin(Margin {
                                    left: 10,
                                    right: 0,
                                    top: 2,
                                    bottom: 2,
                                })
                                .show(ui, |ui| {
                                    let mut fmt = egui::TextFormat::simple(
                                        FontId::proportional(theme::FS_SMALL),
                                        p.text3,
                                    );
                                    fmt.line_height = Some(theme::FS_SMALL * theme::PROSE_LINE);
                                    let mut job =
                                        egui::text::LayoutJob::single_section(preview, fmt);
                                    job.wrap.max_width = (wrap_w - 10.0).max(60.0);
                                    let galley = ui.painter().layout_job(job);
                                    let slot = ui.painter().add(egui::Shape::Noop);
                                    let resp = ui.add(
                                        egui::Label::new(galley)
                                            .selectable(false)
                                            .sense(Sense::click()),
                                    );
                                    ax_btn(&resp, "Mostrar o raciocínio inteiro");
                                    let h = hover_anim(ui, &resp);
                                    let box_r = resp.rect.expand2(Vec2::new(6.0, 3.0));
                                    if h > 0.0 {
                                        ui.painter().set(
                                            slot,
                                            egui::Shape::rect_filled(
                                                box_r,
                                                CornerRadius::same(theme::RADIUS_S),
                                                p.hover.gamma_multiply(h),
                                            ),
                                        );
                                    }
                                    focus_ring(ui, &resp, box_r, theme::RADIUS_S, p);
                                    if hand(resp)
                                        .on_hover_text("Mostrar o raciocínio inteiro")
                                        .clicked()
                                    {
                                        set_temp(ui.ctx(), more_id, true);
                                    }
                                })
                                .response
                                .rect;
                            paint_left_bar(ui.painter(), r, bar_color);
                        }
                    });
                });
            });
        }
        ui.add_space(theme::SPACE_XS);
    }

    /// Bloco de passos do agente. `since` marca o começo quando ainda não há passo (o envio da mensagem).
    fn work_group_layout(
        &mut self,
        sid: u64,
        start: usize,
        steps: &[Msg],
        active: bool,
        plan_visible: bool,
        hidden: usize,
    ) -> super::WorkGroupValue {
        let mut h = crate::util::Fnv64::new();
        for m in steps {
            match m {
                Msg::Tool {
                    name,
                    input,
                    output,
                    is_error,
                    ended_ms,
                    ..
                } => {
                    h.str_fast(name);
                    let ib = input.as_bytes();
                    h.u64(ib.len() as u64);
                    h.bytes(&ib[..ib.len().min(16)]);
                    if ib.len() > 16 {
                        h.bytes(&ib[ib.len() - 16..]);
                    }
                    h.u64(
                        ((output.as_deref().map_or(0, str::len) as u64) << 8)
                            ^ (u64::from(*is_error) << 1)
                            ^ u64::from(*ended_ms != 0),
                    );
                }
                Msg::Thinking { .. } => h.u64(1),
                Msg::Status { text, at_ms, .. } => {
                    h.u64(2);
                    h.str_fast(text);
                    h.u64(*at_ms);
                }
                _ => h.u64(0),
            }
        }
        let last_sig: u64 = h.finish_u64();
        let wg_key: super::WorkGroupKey = (sid, start, steps.len(), active, plan_visible, hidden);
        if let Some((sig, hm, grp, hsum)) = self.work_group_cache.get(&wg_key)
            && *sig == last_sig
        {
            return (
                *sig,
                std::rc::Rc::clone(hm),
                std::rc::Rc::clone(grp),
                hsum.clone(),
            );
        }
        let last_todo = steps
            .iter()
            .rposition(|m| matches!(m, Msg::Tool { name, .. } if is_todo_tool(name)));
        let hidden_mask: std::rc::Rc<[bool]> = steps
            .iter()
            .enumerate()
            .map(|(k, m)| {
                matches!(m, Msg::Tool { name, .. } if is_todo_tool(name))
                    && ((active && plan_visible) || (!active && Some(k) != last_todo))
            })
            .collect::<Vec<_>>()
            .into();
        let single_files: Vec<Option<String>> = steps
            .iter()
            .enumerate()
            .map(|(k, m)| match m {
                Msg::Tool { name, input, .. } if is_edit_tool(name) => {
                    let f = self.facts(sid, start + k, name, input);
                    (f.files.len() == 1).then(|| f.files[0].clone())
                }
                _ => None,
            })
            .collect();
        let groups: std::rc::Rc<[(usize, SmartGroup)]> =
            smart_step_groups(steps, &hidden_mask, |k, _, _| {
                single_files.get(k).cloned().flatten()
            })
            .into();
        let hsum = if hidden > 0 {
            hidden_steps_summary(&steps[..hidden])
        } else {
            String::new()
        };
        if self.work_group_cache.len() > 256 {
            self.work_group_cache.clear();
        }
        self.work_group_cache.insert(
            wg_key,
            (
                last_sig,
                std::rc::Rc::clone(&hidden_mask),
                std::rc::Rc::clone(&groups),
                hsum.clone(),
            ),
        );
        (last_sig, hidden_mask, groups, hsum)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn work_group(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        start: usize,
        steps: &[Msg],
        active: bool,
        turn_recovered: bool,
        plan_visible: bool,
        den: theme::ChatDensity,
        now: u64,
        since: Option<u64>,
        lead_in: Option<String>,
        job_out: &mut Option<String>,
    ) {
        let p = self.theme.palette;
        let first = steps
            .iter()
            .find_map(|m| match m {
                Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
                Msg::Thinking { at_ms, .. } | Msg::Status { at_ms, .. } if *at_ms > 0 => {
                    Some(*at_ms)
                }
                _ => None,
            })
            .or(since);
        let last = if active {
            Some(now)
        } else {
            steps.iter().rev().find_map(|m| match m {
                Msg::Tool {
                    ended_ms,
                    started_ms,
                    ..
                } if *ended_ms > 0 || *started_ms > 0 => Some((*ended_ms).max(*started_ms)),
                Msg::Thinking { at_ms, .. } | Msg::Status { at_ms, .. } if *at_ms > 0 => {
                    Some(*at_ms)
                }
                _ => None,
            })
        };
        let secs = first.zip(last).map(|(a, b)| b.saturating_sub(a) / 1000);
        let n = steps
            .iter()
            .filter(|m| matches!(m, Msg::Tool { .. }))
            .count();
        let (mut unrecovered_failed, mut recovered_failed) = (0usize, 0usize);
        let (mut bg_jobs, mut bg_failed, mut bg_canceled) = (0usize, 0usize, 0usize);
        for (k, m) in steps.iter().enumerate() {
            match m {
                Msg::Tool { is_error: true, .. } => {
                    if step_is_recovered(steps, k, turn_recovered) {
                        recovered_failed += 1;
                    } else {
                        unrecovered_failed += 1;
                    }
                }
                Msg::Status {
                    is_error: false,
                    text,
                    ..
                } => {
                    if let Some(job) = job_notice(text) {
                        bg_jobs += 1;
                        if job.failed {
                            bg_failed += 1;
                        } else if job.canceled {
                            bg_canceled += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        let total_fail = unrecovered_failed + bg_failed;
        let reduce = self.store.settings.reduce_motion;
        let waiting_on = if active && steps.is_empty() {
            self.turn_model(sid)
        } else {
            String::new()
        };
        let (find_hits_rc, find_focus_hit, find_scroll_hit) =
            match (&self.tcache.find, &self.tcache.find_hits) {
                (Some(f), Some((fid, _, _, _, h))) if *fid == sid && !f.query.trim().is_empty() => {
                    (Some(h.clone()), h.get(f.current).copied(), f.scroll)
                }
                _ => (None, None, false),
            };
        let find_hits_slice: &[usize] = find_hits_rc.as_deref().unwrap_or(&[]);
        let find_inside_work = !steps.is_empty()
            && find_focus_hit.is_some_and(|h| (start..start + steps.len()).contains(&h));
        let id = ui.make_persistent_id(("work", sid, start));
        let live = anim(ui, id.with("vivo"), active);
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, active);
        let key = (sid, start);
        if active {
            if self.auto_open.insert(key)
                && !self.user_toggled_work.contains(&key)
                && !state.is_open()
            {
                state.set_open(true);
            }
        } else if self.auto_open.contains(&key)
            && !self.user_toggled_work.contains(&key)
            && self.auto_closed.insert(key)
        {
            state.set_open(false);
        }
        let work_open = state.is_open() || find_inside_work;
        let doing = active
            .then(|| {
                Doing::of(
                    steps,
                    self.activity.get(&sid).map(String::as_str),
                    self.subagent_pulse(sid),
                )
            })
            .and_then(|d| {
                if work_open {
                    d.beyond_steps()
                } else {
                    d.label()
                }
            })
            .map(|a| lower_first(&a));
        let base_title = work_title(active, secs, n, doing.as_deref());
        let title = match lead_in {
            Some(lead) if !lead.is_empty() => format!("{base_title} · {}", lower_first(&lead)),
            _ => base_title.clone(),
        };
        let main = if active || n == 0 {
            None
        } else {
            self.work_main_file(sid, start, steps)
        };
        let open_eased = if find_inside_work {
            1.0
        } else {
            ease_to(
                ui.ctx(),
                id.with("open-t"),
                if work_open { 1.0 } else { 0.0 },
                theme::MOTION_MOVE,
            )
        };
        let shut = 1.0 - open_eased;
        let (fail_pill, sticky_fail_label, fail_color) = if total_fail > 0 {
            let lbl = plural(total_fail, "falhou", "falharam");
            (Some((lbl.clone(), p.danger)), Some(lbl), p.danger)
        } else if recovered_failed > 0 {
            let lbl = plural(recovered_failed, "recuperada", "recuperadas");
            (Some((lbl.clone(), p.warning)), Some(lbl), p.warning)
        } else {
            (None, None, p.text3)
        };
        let bg_pill = (bg_jobs > 0 && shut > 0.05).then(|| {
            let label = format!("{} · 2º plano", plural(bg_jobs, "cmd", "cmds"));
            let tint = if bg_failed > 0 {
                Some(p.danger)
            } else if bg_canceled > 0 {
                Some(p.warning)
            } else {
                None
            };
            (label, tint)
        });
        let rich_bg = self
            .backdrop
            .is_rich_on(&self.store.settings.backdrop, true);
        let card_tint = if total_fail > 0 {
            Some(p.danger)
        } else if recovered_failed > 0 && !active {
            Some(p.warning)
        } else {
            None
        };
        let surface = theme::adaptive_surface(&p, theme::SurfaceRole::Card, rich_bg, card_tint);
        let card_fill = surface.fill;
        let card_stroke = card_tint.map_or(
            surface
                .stroke
                .lerp_to_gamma(p.border_strong, 0.35 * open_eased),
            |c| p.border.lerp_to_gamma(c, 0.22 + 0.12 * open_eased),
        );

        let drawn = steps.len();
        let all_id = id.with("todos");
        let show_all = temp_flag(ui, all_id) || find_inside_work;
        let live_phase = active
            .then(|| self.activity.get(&sid).and_then(|a| work_live_phase(a)))
            .flatten();
        let hidden = if active && !show_all && drawn > KEEP_STEPS + 1 {
            drawn - KEEP_STEPS
        } else {
            0
        };

        let mut copied = false;
        let mut open_diff: Option<String> = None;
        let mut header_rect_out = egui::Rect::NOTHING;

        let card_shadow = egui::epaint::Shadow {
            offset: [0, 1],
            blur: 5,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 0x36 } else { 0x10 }),
        };
        let card_resp = egui::Frame::new()
            .fill(card_fill)
            .stroke(Stroke::new(1.0, card_stroke))
            .shadow(card_shadow)
            .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
            .inner_margin(Margin {
                left: 8,
                right: 8,
                top: 4,
                bottom: egui::lerp(4.0..=6.0, open_eased).round() as i8,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;

                let header = ui.horizontal(|ui| {
                    let font = FontId::proportional(theme::FS_UI);
                    let small = FontId::proportional(theme::FS_SMALL);
                    let cap = FontId::proportional(theme::FS_CAPTION);
                    let avail = ui.available_width();
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(avail, theme::ROW_DENSE.max(24.0)),
                        Sense::click(),
                    );
                    let resp = hand(resp);
                    header_rect_out = r;
                    let said = if total_fail > 0 {
                        format!(
                            "{title}, {}",
                            plural(total_fail, "passo falhou", "passos falharam")
                        )
                    } else if recovered_failed > 0 {
                        format!(
                            "{title}, {}",
                            plural(recovered_failed, "falha recuperada", "falhas recuperadas")
                        )
                    } else {
                        title.clone()
                    };
                    ax_sel(&resp, state.is_open(), &said);
                    let h = anim(ui, resp.id.with("hover"), resp.hovered());
                    let press = if resp.is_pointer_button_down_on() {
                        1.0
                    } else {
                        0.0
                    };
                    let hfill = p
                        .hover
                        .lerp_to_gamma(p.border, press)
                        .gamma_multiply((0.28 * live).max(h).max(press));
                    if hfill.a() > 0 {
                        rect_fill(ui.painter(), r, theme::RADIUS_S, hfill);
                    }
                    paint_chevron(
                        ui.painter(),
                        r.left_center() + Vec2::new(theme::TIMELINE_CHEVRON_X - 8.0, 0.0),
                        open_eased,
                        p.text3.lerp_to_gamma(p.ink, h),
                    );
                    let c = p.text3.lerp_to_gamma(p.text2, live).lerp_to_gamma(p.ink, h);
                    let text_start = r.left() + (theme::TIMELINE_TEXT_X - 8.0);
                    let measure_title = |s: &str| {
                        if active {
                            tabular_width(ui.painter(), s, &font)
                        } else {
                            plain_width(ui.painter(), s, font.clone())
                        }
                    };
                    let base_w = measure_title(&base_title);
                    let title_w = measure_title(&title);
                    let pulse_factor = if active { 1.0 } else { live };
                    let pulse_reserve = 18.0 * pulse_factor;
                    let fail_pill_m = fail_pill.as_ref().map(|(lbl, col)| {
                        (
                            measure_status_pill(ui.painter(), lbl, cap.clone(), *col),
                            *col,
                        )
                    });
                    let mut right_edge = r.right() - 4.0;
                    if let Some(((fg_g, fg_sz), fg_col)) = fail_pill_m {
                        let px = right_edge - fg_sz.x;
                        if px >= text_start + base_w.min(180.0) + pulse_reserve + 10.0 {
                            paint_status_pill(
                                ui.painter(),
                                &p,
                                egui::pos2(px, r.center().y),
                                (fg_g, fg_sz),
                                fg_col,
                                Some(fg_col),
                                1.0,
                            );
                            right_edge = px - 6.0;
                        }
                    }
                    if let Some((bg_lbl, bg_tint)) = &bg_pill {
                        let bg_fg = bg_tint.unwrap_or(p.text2);
                        let (bg_g, bg_sz) =
                            measure_status_pill(ui.painter(), bg_lbl, cap.clone(), bg_fg);
                        let px = right_edge - bg_sz.x;
                        if px >= text_start + title_w + pulse_reserve + 10.0 {
                            paint_status_pill(
                                ui.painter(),
                                &p,
                                egui::pos2(px, r.center().y),
                                (bg_g, bg_sz),
                                bg_fg,
                                *bg_tint,
                                shut,
                            );
                            right_edge = px - 6.0;
                        }
                    }
                    if let Some(f) = &main
                        && shut > 0.01
                    {
                        let fg = measure_text(ui.painter(), &elide_middle(f, 32), small);
                        let fx = right_edge - fg.size().x;
                        if fx >= text_start + title_w + pulse_reserve + 12.0 {
                            galley_mid_y(
                                ui.painter(),
                                fx,
                                r.center().y,
                                fg,
                                p.text3.lerp_to_gamma(p.text2, h).gamma_multiply(shut),
                            );
                            right_edge = fx - 8.0;
                        }
                    }
                    let title_max = (right_edge - text_start - pulse_reserve).max(40.0);
                    if active {
                        let painted_w = if title_w <= title_max {
                            paint_tabular(
                                ui.painter(),
                                egui::pos2(text_start, r.center().y),
                                &title,
                                &font,
                                c,
                            )
                        } else {
                            paint_elided(
                                ui.painter(),
                                egui::pos2(text_start, r.center().y),
                                &title,
                                font,
                                c,
                                title_max,
                            )
                            .width()
                        };
                        let dot_x = (text_start + painted_w + 10.0).min(right_edge - 6.0);
                        paint_live_pulse(
                            ui.painter(),
                            ui.ctx(),
                            egui::pos2(dot_x, r.center().y),
                            &p,
                            reduce,
                        );
                    } else {
                        paint_elided(
                            ui.painter(),
                            egui::pos2(text_start, r.center().y),
                            &title,
                            font,
                            c,
                            title_max,
                        );
                        if live > 0.01 {
                            let dot_x = (text_start + title_w.min(title_max) + 10.0)
                                .min(right_edge - 6.0);
                            ui.painter().circle_filled(
                                egui::pos2(dot_x, r.center().y),
                                2.5,
                                p.accent.gamma_multiply(0.55 * live),
                            );
                        }
                    }
                    focus_ring(ui, &resp, r, theme::RADIUS_S, &p);
                    resp
                });
                let open_stamp = id.with("opened-at");
                if header.inner.clicked() {
                    state.toggle(ui);
                    self.user_toggled_work.insert(key);
                    if state.is_open() && !active && !reduce {
                        set_temp(ui.ctx(), open_stamp, ui.input(|i| i.time));
                    } else if !state.is_open() {
                        ui.data_mut(|d| d.remove::<f64>(open_stamp));
                    }
                }
                if let Some(next) = arrow_open_change(ui, &header.inner, work_open) {
                    state.set_open(next);
                    self.user_toggled_work.insert(key);
                    if next && !active && !reduce {
                        set_temp(ui.ctx(), open_stamp, ui.input(|i| i.time));
                    } else if !next {
                        ui.data_mut(|d| d.remove::<f64>(open_stamp));
                    }
                }
                if !work_open {
                    ui.data_mut(|d| d.remove::<f64>(open_stamp));
                }
                let opened_at = (!reduce && work_open)
                    .then(|| ui.data(|d| d.get_temp::<f64>(open_stamp)))
                    .flatten();
                let mut stagger_running = false;
                state.store(ui.ctx());

                eased_collapse(ui, id.with("body"), work_open, |ui| {
                    let (_, hidden_mask, groups, hidden_summary) =
                        self.work_group_layout(sid, start, steps, active, plan_visible, hidden);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(theme::TIMELINE_CHEVRON_X);
                        let top = ui.cursor().top();
                        let mut guide_end = top;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add_space(theme::SPACE_XXS);
                            if hidden > 0 {
                                let target =
                                    format!("{} anteriores", plural(hidden, "passo", "passos"));
                                let fold = tool_row(
                                    ui,
                                    &p,
                                    StepRow {
                                        glyph: "ok",
                                        verb: "Concluiu",
                                        target: &target,
                                        note: (!hidden_summary.is_empty())
                                            .then_some(hidden_summary.as_str()),
                                        row_h: den.tool_row_h,
                                        chevron: Some(0.0),
                                        ..StepRow::PLAIN
                                    },
                                );
                                guide_end = fold.resp.rect.center().y;
                                if fold
                                    .resp
                                    .on_hover_text(
                                        "Clique para expandir todos os passos anteriores",
                                    )
                                    .clicked()
                                {
                                    set_temp(ui.ctx(), all_id, true);
                                }
                            }
                            let durs: Vec<u64> = steps
                                .iter()
                                .map(|m| match m {
                                    Msg::Tool {
                                        started_ms,
                                        ended_ms,
                                        output: Some(_),
                                        ..
                                    } if *started_ms > 0 => ended_ms.saturating_sub(*started_ms),
                                    _ => 0,
                                })
                                .collect();
                            let max_ms = durs.iter().copied().max().unwrap_or(0);
                            let ruler = n >= 3 && max_ms >= 2000;
                            let tail = if active {
                                self.live_tail.get(&sid).cloned().unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            let has_subagent_step = steps.iter().any(|m| {
                                matches!(
                                    m,
                                    Msg::Tool { name, .. }
                                        if ToolKind::from_name(name) == ToolKind::Subagent
                                )
                            });
                            let live_subagents_pair = has_subagent_step
                                .then(|| self.session_subagents_arc(sid))
                                .flatten();
                            let live_subagents_captured_at =
                                live_subagents_pair.as_ref().map(|(at, _)| *at);
                            let live_subagents: &[crate::slim::SubagentInfo] = live_subagents_pair
                                .as_ref()
                                .map(|(_, arc)| arc.as_ref())
                                .unwrap_or(&[]);
                            if live_subagents
                                .iter()
                                .any(|s| s.status == crate::slim::SubagentStatus::Running)
                            {
                                ui.ctx().request_repaint_after(Duration::from_secs(1));
                            }
                            let idle = !self.busy(sid) && !self.waiting_held.contains_key(&sid);
                            let last_tool =
                                steps.iter().rposition(|m| matches!(m, Msg::Tool { .. }));
                            let mut tool_ctx = ToolStepCtx {
                                sid,
                                start,
                                work_id: id,
                                steps,
                                hidden_mask: &hidden_mask,
                                now,
                                active,
                                idle,
                                reduce,
                                turn_recovered,
                                ruler,
                                max_ms,
                                durs: &durs,
                                tail: &tail,
                                live_subagents,
                                live_subagents_captured_at,
                                last_tool,
                                den,
                                p,
                                find_hits: find_hits_slice,
                                find_focus_hit,
                                find_scroll_hit,
                                copied: &mut copied,
                                open_diff: &mut open_diff,
                                job_out,
                            };
                            let mut skip_to = 0;
                            let mut vis_idx = 0usize;
                            fn step_row_stagger(
                                ui: &mut Ui,
                                opened_at: Option<f64>,
                                vis_idx: &mut usize,
                                stagger_running: &mut bool,
                                add: impl FnOnce(&mut Ui),
                            ) {
                                if let Some(since) = opened_at {
                                    let delay = ((*vis_idx).min(5) as f64) * 0.018;
                                    let elap = ui.input(|inp| inp.time) - since - delay;
                                    *vis_idx += 1;
                                    if elap < theme::MOTION_MOVE as f64 {
                                        *stagger_running = true;
                                        let alpha = if elap <= 0.0 {
                                            0.0
                                        } else {
                                            egui::emath::easing::cubic_out(
                                                (elap / theme::MOTION_MOVE as f64) as f32,
                                            )
                                        };
                                        ui.scope(|ui| {
                                            ui.multiply_opacity(alpha);
                                            add(ui);
                                        });
                                        return;
                                    }
                                }
                                add(ui);
                            }
                            for (k, m) in steps.iter().enumerate().take(drawn).skip(hidden) {
                                if k < skip_to || hidden_mask[k] {
                                    continue;
                                }
                                if let Some((_, grp)) = groups.iter().find(|(g, _)| *g == k) {
                                    step_row_stagger(
                                        ui,
                                        opened_at,
                                        &mut vis_idx,
                                        &mut stagger_running,
                                        |ui| {
                                            skip_to = self.render_smart_group(
                                                ui,
                                                &mut tool_ctx,
                                                k,
                                                grp,
                                                &mut guide_end,
                                            );
                                        },
                                    );
                                    continue;
                                }
                                match m {
                                    Msg::Tool { .. } => {
                                        step_row_stagger(
                                            ui,
                                            opened_at,
                                            &mut vis_idx,
                                            &mut stagger_running,
                                            |ui| {
                                                if let Some(row_rect) =
                                                    self.render_tool_step(ui, &mut tool_ctx, k, 0.0)
                                                {
                                                    guide_end = row_rect.center().y;
                                                }
                                            },
                                        );
                                    }
                                    Msg::Thinking { text, at_ms } => {
                                        let abs = start + k;
                                        let is_hit = find_hits_slice.binary_search(&abs).is_ok();
                                        let focus_scroll =
                                            find_focus_hit == Some(abs) && find_scroll_hit;
                                        let live_thinking = active
                                            && k + 1 == steps.len()
                                            && live_phase
                                                .as_deref()
                                                .is_none_or(|ph| ph.starts_with("Pensando"));
                                        step_row_stagger(
                                            ui,
                                            opened_at,
                                            &mut vis_idx,
                                            &mut stagger_running,
                                            |ui| {
                                                Self::render_thinking_step(
                                                    ui,
                                                    &p,
                                                    den,
                                                    sid,
                                                    start,
                                                    k,
                                                    steps,
                                                    text,
                                                    *at_ms,
                                                    live_thinking,
                                                    now,
                                                    reduce,
                                                    is_hit.then_some((is_hit, focus_scroll)),
                                                    &mut guide_end,
                                                    &mut self.tcache.think_stream_md,
                                                );
                                            },
                                        );
                                    }
                                    Msg::Status {
                                        is_error: false,
                                        text,
                                        at_ms,
                                    } => {
                                        if let Some(job) = job_notice(text) {
                                            let (j_enter, _) = step_motion_tick(
                                                ui, now, *at_ms, *at_ms, false, reduce,
                                            );
                                            step_row_stagger(
                                                ui,
                                                opened_at,
                                                &mut vis_idx,
                                                &mut stagger_running,
                                                |ui| {
                                                    let resp = paint_bg_job_row(
                                                        ui,
                                                        &p,
                                                        &job,
                                                        false,
                                                        den.tool_row_h,
                                                        j_enter,
                                                    );
                                                    guide_end = resp.rect.center().y;
                                                    if resp.clicked() {
                                                        *tool_ctx.job_out = Some(job.id.to_string());
                                                    }
                                                },
                                            );
                                        } else if text == "Um comando em segundo plano terminou; o Slim continuou." {
                                            step_row_stagger(
                                                ui,
                                                opened_at,
                                                &mut vis_idx,
                                                &mut stagger_running,
                                                |ui| {
                                                    let (row, _) = ui.allocate_exact_size(
                                                        Vec2::new(ui.available_width(), den.tool_row_h.min(20.0)),
                                                        Sense::hover(),
                                                    );
                                                    paint_text(
                                                        ui.painter(),
                                                        row.left_center() + Vec2::new(STEP_TEXT_X, 0.0),
                                                        egui::Align2::LEFT_CENTER,
                                                        "Continuou após comando em 2º plano",
                                                        FontId::proportional(theme::FS_CAPTION),
                                                        p.text3,
                                                    );
                                                    guide_end = row.center().y;
                                                },
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if stagger_running {
                                ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
                            } else if opened_at.is_some() {
                                ui.data_mut(|d| d.remove::<f64>(open_stamp));
                            }
                            let thinking_now = matches!(steps.last(), Some(Msg::Thinking { .. }))
                                && live_phase
                                    .as_deref()
                                    .is_none_or(|ph| ph.starts_with("Pensando"));
                            if active
                                && !thinking_now
                                && steps
                                    .last()
                                    .is_none_or(|m| !matches!(m, Msg::Tool { output: None, .. }))
                            {
                                let r = ui.horizontal(|ui| {
                                    ui.add_space(theme::SPACE_L);
                                    let idle_lbl = if let Some(phase) = &live_phase {
                                        phase.clone()
                                    } else if !steps.is_empty() {
                                        "Pensando…".to_string()
                                    } else if waiting_on.is_empty() {
                                        "Esperando o agente…".to_string()
                                    } else {
                                        format!("Esperando a resposta de {waiting_on}…")
                                    };
                                    let fade = phase_fade_alpha(
                                        ui.ctx(),
                                        id.with("fase-fade"),
                                        &idle_lbl,
                                        reduce,
                                    );
                                    shimmer_alpha(ui, &idle_lbl, theme::FS_UI, &p, reduce, fade);
                                });
                                guide_end = r.response.rect.center().y;
                            }
                            ui.add_space(theme::SPACE_XXS);
                        });
                        let x = ui.min_rect().left() + 6.0;
                        let end = top
                            + ease_to(
                                ui.ctx(),
                                id.with("guia"),
                                guide_end - top,
                                theme::MOTION_MOVE,
                            );
                        if end > top {
                            let base = p.border.lerp_to_gamma(p.border_strong, 0.6);
                            ui.painter().vline(x, top..=end, Stroke::new(1.0, base));
                            if active || live > 0.01 {
                                let glow_a = if active { 1.0 } else { live };
                                let pulse = if reduce {
                                    0.45
                                } else if active {
                                    let wave =
                                        0.5 + 0.5 * (ui.input(|i| i.time) as f32 * 2.4).sin();
                                    0.25 + 0.55 * wave
                                } else {
                                    0.45
                                };
                                ui.painter().vline(
                                    x,
                                    top..=(top + 10.0).min(end),
                                    Stroke::new(
                                        1.2,
                                        p.accent.gamma_multiply(0.32 * pulse * glow_a),
                                    ),
                                );
                                ui.painter().vline(
                                    x,
                                    (end - 22.0).max(top)..=end,
                                    Stroke::new(
                                        1.5,
                                        p.accent.gamma_multiply(0.55 * pulse * glow_a),
                                    ),
                                );
                                ui.painter().circle_filled(
                                    egui::pos2(x, end),
                                    2.0,
                                    p.accent.gamma_multiply(0.75 * pulse * glow_a),
                                );
                                if active && !reduce {
                                    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
                                }
                            }
                        }
                    });
                });
            });
        let card_r = card_resp.response.rect;
        if active {
            let pulse = if reduce {
                0.75
            } else {
                0.45 + 0.55 * ((ui.input(|i| i.time) as f32 * 2.6).sin() * 0.5 + 0.5)
            };
            ui.painter().rect_stroke(
                card_r,
                CornerRadius::same(theme::BLOCK_RADIUS),
                Stroke::new(1.0, p.accent.gamma_multiply(0.28 * pulse)),
                egui::StrokeKind::Inside,
            );
        }
        if p.dark {
            let inset = f32::from(theme::BLOCK_RADIUS);
            ui.painter().line_segment(
                [
                    egui::pos2(card_r.left() + inset, card_r.top() + 1.0),
                    egui::pos2(card_r.right() - inset, card_r.top() + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(0x10)),
            );
        }
        let body_bottom = card_r.bottom();
        if timeline_polish::paint_sticky_work_header(
            ui,
            &p,
            ui.clip_rect(),
            header_rect_out,
            body_bottom,
            ui.max_rect().x_range(),
            &title,
            sticky_fail_label.as_deref(),
            fail_color,
            active,
            open_eased,
            rich_bg,
            timeline_polish::StickyExtra {
                main_file: main.as_deref(),
                bg_pill: bg_pill.as_ref().map(|(l, t)| (l.as_str(), *t)),
            },
            id.with("sticky"),
        ) {
            state.set_open(false);
            state.store(ui.ctx());
            self.user_toggled_work.insert(key);
        }
        let after =
            den.after_work_closed + (den.after_work_open - den.after_work_closed) * open_eased;
        ui.add_space((after - ui.spacing().item_spacing.y).max(2.0));
        if copied {
            self.toast_with("Saída copiada.", ToastIcon::Ok, None);
        }
        if let Some(file) = open_diff {
            self.show_file_diff(ui.ctx(), sid, &file);
        }
    }

    /// O arquivo mais mexido de um bloco de passos (só o nome), para o cabeçalho fechado.
    pub(in crate::app) fn work_main_file(
        &mut self,
        sid: u64,
        start: usize,
        steps: &[Msg],
    ) -> Option<String> {
        let mut edited = Vec::new();
        for (k, m) in steps.iter().enumerate() {
            if let Msg::Tool {
                name,
                input,
                is_error: false,
                ..
            } = m
                && is_edit_tool(name)
            {
                edited.extend(
                    self.facts(sid, start + k, name, input)
                        .files
                        .iter()
                        .cloned(),
                );
            }
        }
        main_file(&edited).map(|f| {
            Path::new(&f)
                .file_name()
                .map_or(f.clone(), |n| n.to_string_lossy().into_owned())
        })
    }

    /// O estado do git de cada arquivo de um cartão de mudanças, quando já se sabe.
    pub(in crate::app) fn turn_file_marks(
        &mut self,
        ctx: &egui::Context,
        sid: u64,
        files: &[TurnFile],
    ) -> Vec<Option<GitMark>> {
        let Some(proj) = self
            .store
            .session(sid)
            .and_then(|s| self.store.project(s.project_id))
            .cloned()
        else {
            return vec![None; files.len()];
        };
        let ws_dir = self.active_workspace_dir(&proj);
        self.switch_ws_project(proj.id);
        self.sync_ws_dir(ctx, &ws_dir);
        if self.fs_kind(&ws_dir) == FsKind::Dir {
            self.poll_changes(ctx, &proj);
        }
        let p = self.theme.palette;
        files
            .iter()
            .map(|f| {
                let path = Path::new(&f.path);
                let abs = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    ws_dir.join(f.path.trim_start_matches("./"))
                };
                self.ws
                    .changes
                    .changed
                    .get(&abs)
                    .map(|code| change_mark(code, &p))
            })
            .collect()
    }

    /// Abre a aba Mudanças do painel com o diff do arquivo (o caminho como o agente escreveu).
    pub(in crate::app) fn show_file_diff(&mut self, ctx: &egui::Context, sid: u64, file: &str) {
        self.show_file_diff_mode(ctx, sid, file, false);
    }

    pub(in crate::app) fn show_file_diff_mode(
        &mut self,
        ctx: &egui::Context,
        sid: u64,
        file: &str,
        staged: bool,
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
        self.open_ws_tab(Some(proj.id), WsTab::Changes);
        self.sync_ws_dir(ctx, &ws_dir);
        let rel = rel_to_workspace(Path::new(file), &ws_dir, &proj.path);
        self.ws.diff.staged = staged;
        self.ws.diff.diff = Ok(workspace::Diff::default());
        self.ws.diff.file = Some(rel.clone());
        self.load_diff(ctx, &proj, rel, staged);
    }
}

/// O arquivo que mais aparece (no empate, o que apareceu primeiro).
pub(in crate::app) fn main_file(files: &[String]) -> Option<String> {
    let mut best: Option<(&String, usize)> = None;
    for f in files {
        let n = files.iter().filter(|x| *x == f).count();
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((f, n));
        }
    }
    best.map(|(f, _)| f.clone())
}

/// Um arquivo que o turno mudou e as linhas somadas. `counted` cai quando algum passo não diz
/// quanto mexeu nele (um patch de vários arquivos dá só o total).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct TurnFile {
    pub(in crate::app) path: String,
    pub(in crate::app) added: usize,
    pub(in crate::app) removed: usize,
    pub(in crate::app) counted: bool,
}

pub(in crate::app) fn add_turn_files(
    out: &mut Vec<TurnFile>,
    files: &[String],
    stats: Option<(usize, usize)>,
) {
    let single = if files.len() == 1 { stats } else { None };
    for f in files {
        let at = match out.iter().position(|t| &t.path == f) {
            Some(n) => n,
            None => {
                out.push(TurnFile {
                    path: f.clone(),
                    added: 0,
                    removed: 0,
                    counted: true,
                });
                out.len() - 1
            }
        };
        match single {
            Some((a, d)) => {
                out[at].added += a;
                out[at].removed += d;
            }
            None => out[at].counted = false,
        }
    }
}

pub(in crate::app) const CARD_FILES: usize = 5;
pub(in crate::app) const CARD_ROW_H: f32 = 24.0;
pub(in crate::app) const TURNS_OPEN: usize = 3;

/// O que um turno recolhido conta de si: quantos passos e quantos arquivos editados.
#[cfg(test)]
pub(in crate::app) fn turn_fold_meta(msgs: &[Msg]) -> (u16, u16) {
    let mut steps = 0u16;
    let mut files: Vec<String> = Vec::new();
    for m in msgs {
        if let Msg::Tool {
            name,
            input,
            is_error,
            ..
        } = m
        {
            steps = steps.saturating_add(1);
            if !*is_error {
                for f in edited_files(name, input) {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
            }
        }
    }
    (steps, files.len().min(usize::from(u16::MAX)) as u16)
}

/// Informações mostradas no card resumo de um turno recolhido.
pub(in crate::app) struct FoldedTurnInfo<'a> {
    pub(in crate::app) ask: &'a str,
    pub(in crate::app) reply_preview: &'a str,
    pub(in crate::app) steps: u16,
    pub(in crate::app) files: u16,
    pub(in crate::app) errors: u16,
    pub(in crate::app) at_ms: u64,
    pub(in crate::app) now_ms: u64,
    pub(in crate::app) offset_s: i64,
    pub(in crate::app) rich_bg: bool,
}

/// Um turno antigo recolhido: card compacto de até 2 linhas com pedido, metadados, erros e prévia
/// da resposta. O clique expande o turno completo.
pub(in crate::app) fn folded_turn(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    info: FoldedTurnInfo<'_>,
) -> egui::Response {
    let ask = info.ask.lines().next().unwrap_or("");
    let has_preview = !info.reply_preview.is_empty();
    let card_h = if has_preview {
        46.0
    } else {
        theme::ROW_H + 4.0
    };
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), card_h), Sense::hover());
    let resp = ui.interact(r, id, Sense::click());
    ax_sel(&resp, false, &format!("Turno recolhido: {ask}"));
    if ui.is_rect_visible(r) {
        let h = anim(ui, id.with("hover"), resp.hovered());
        let press = if resp.is_pointer_button_down_on() {
            1.0
        } else {
            0.0
        };
        let tint = (info.errors > 0).then_some(p.danger);
        let surface = theme::adaptive_surface(p, theme::SurfaceRole::Card, info.rich_bg, tint);
        let fill = surface
            .fill
            .lerp_to_gamma(p.hover, h * 0.65)
            .lerp_to_gamma(p.border, press * 0.35);
        rect_box(
            ui.painter(),
            r,
            theme::RADIUS_M,
            fill,
            Stroke::new(1.0, surface.stroke.lerp_to_gamma(p.border_strong, h * 0.4)),
        );
        let line1_y = if has_preview {
            r.top() + 14.0
        } else {
            r.center().y
        };
        paint_chevron(
            ui.painter(),
            egui::pos2(r.left() + theme::TIMELINE_CHEVRON_X, line1_y),
            0.0,
            p.text3.lerp_to_gamma(p.ink, h),
        );
        let cap = FontId::proportional(theme::FS_CAPTION);
        let mut right_x = r.right() - theme::SPACE_M;
        let err_lbl = (info.errors > 0).then(|| plural(usize::from(info.errors), "erro", "erros"));
        if let Some(ref elbl) = err_lbl {
            let m = measure_status_pill(ui.painter(), elbl, cap.clone(), p.danger);
            let px = right_x - m.1.x;
            paint_status_pill(
                ui.painter(),
                p,
                egui::pos2(px, line1_y),
                m,
                p.danger,
                Some(p.danger),
                1.0,
            );
            right_x = px - 6.0;
        }
        let meta = match (info.steps, info.files) {
            (0, _) => "só resposta".to_string(),
            (s, 0) => plural(usize::from(s), "passo", "passos"),
            (s, f) => format!(
                "{} · {}",
                plural(usize::from(s), "passo", "passos"),
                plural(usize::from(f), "arquivo", "arquivos")
            ),
        };
        let time_s = (info.at_ms > 0)
            .then(|| store::clock(info.at_ms, info.offset_s))
            .filter(|s| !s.is_empty());
        let _ = info.now_ms;
        let meta_full = match time_s {
            Some(t) => format!("{meta} · {t}"),
            None => meta,
        };
        let meta_r = paint_text(
            ui.painter(),
            egui::pos2(right_x, line1_y),
            egui::Align2::RIGHT_CENTER,
            &meta_full,
            cap,
            p.text3,
        );
        let text_x = r.left() + theme::TIMELINE_TEXT_X;
        paint_elided(
            ui.painter(),
            egui::pos2(text_x, line1_y),
            ask,
            FontId::proportional(theme::FS_UI),
            p.text2.lerp_to_gamma(p.ink, h),
            (meta_r.left() - text_x - theme::SPACE_L).max(40.0),
        );
        if has_preview {
            paint_elided(
                ui.painter(),
                egui::pos2(text_x, r.top() + 33.0),
                &format!("↳ {}", info.reply_preview),
                FontId::proportional(theme::FS_SMALL),
                p.text3.lerp_to_gamma(p.text2, h),
                (r.right() - theme::SPACE_M - text_x).max(40.0),
            );
        }
        focus_ring(ui, &resp, r, theme::RADIUS_M, p);
    }
    hand(resp).on_hover_text("Abrir o turno")
}

pub(in crate::app) const CARD_TEXT_X: f32 = 24.0;
pub(in crate::app) const CARD_ROW_RADIUS: u8 = theme::BLOCK_RADIUS - theme::SPACE_XS as u8;

pub(in crate::app) enum CardPick {
    File(String),
    All,
    Lead,
    Review,
}

pub(in crate::app) struct CardLead<'a> {
    pub(in crate::app) text: &'a str,
    pub(in crate::app) color: Color32,
    pub(in crate::app) tip: &'a str,
    pub(in crate::app) toggles: bool,
}

pub(in crate::app) struct CardSpec<'a> {
    pub(in crate::app) id: Id,
    pub(in crate::app) files: &'a [TurnFile],
    pub(in crate::app) marks: &'a [Option<GitMark>],
    pub(in crate::app) lead: Option<CardLead<'a>>,
    pub(in crate::app) rich_bg: bool,
}

/// Cartão no fim do turno com os arquivos que ele mudou: cada linha abre o diff do arquivo no
/// painel; "Ver todas" abre a aba Mudanças. `foot` desenha o pé do cartão, na mesma moldura.
pub(in crate::app) fn changes_card(
    ui: &mut Ui,
    p: &Palette,
    spec: CardSpec<'_>,
    foot: impl FnOnce(&mut Ui),
) -> Option<CardPick> {
    let CardSpec {
        id,
        files,
        marks,
        lead,
        rich_bg,
    } = spec;
    let mut pick = None;
    let surface = theme::adaptive_surface(p, theme::SurfaceRole::Card, rich_bg, None);
    let diff_shadow = egui::epaint::Shadow {
        offset: [0, 1],
        blur: 5,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 0x36 } else { 0x10 }),
    };
    let diff_resp = egui::Frame::new()
        .fill(surface.fill)
        .stroke(Stroke::new(1.0, surface.stroke))
        .shadow(diff_shadow)
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .inner_margin(Margin::same(theme::SPACE_XS as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let font = FontId::proportional(theme::FS_SMALL);
            let (head, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), CARD_ROW_H), Sense::hover());
            let free_right = child_in(
                ui,
                head.shrink2(Vec2::new(6.0, 0.0)),
                Layout::right_to_left(Align::Center),
                |link| {
                    link.spacing_mut().item_spacing.x = 8.0;
                    if text_link(link, "Ver todas", theme::FS_SMALL, p)
                        .on_hover_text("Abre a aba Mudanças do painel do projeto")
                        .clicked()
                    {
                        pick = Some(CardPick::All);
                    }
                    let rev = text_link(link, "Revisar", theme::FS_SMALL, p);
                    let fr = rev.rect.left() - 6.0;
                    if rev
                        .on_hover_text("Revisar alterações deste turno em modo somente leitura")
                        .clicked()
                    {
                        pick = Some(CardPick::Review);
                    }
                    fr
                },
            );
            let title = plural(files.len(), "arquivo alterado", "arquivos alterados");
            let mut x = head.left() + 10.0;
            if let Some(lead) = &lead {
                let g = ui
                    .painter()
                    .layout_no_wrap(lead.text.to_owned(), font.clone(), lead.color);
                let avail_lead = (free_right - x - 48.0).max(28.0);
                let lw = g.size().x.min(avail_lead);
                let lr = egui::Rect::from_min_size(
                    egui::pos2(x, head.center().y - g.size().y / 2.0),
                    Vec2::new(lw, g.size().y),
                );
                let resp = ui.interact(
                    lr,
                    id.with("fim"),
                    if lead.toggles {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                paint_elided(
                    ui.painter(),
                    lr.left_center(),
                    lead.text,
                    font.clone(),
                    lead.color,
                    avail_lead,
                );
                if lead.toggles {
                    ax_btn(&resp, &format!("{}: mostrar os passos", lead.text));
                    let lh = anim(ui, id.with("fim-h"), resp.hovered());
                    if lh > 0.0 {
                        ui.painter().hline(
                            lr.x_range(),
                            lr.bottom() - 1.0,
                            Stroke::new(1.0, lead.color.gamma_multiply(lh)),
                        );
                    }
                    focus_ring(ui, &resp, lr.expand(2.0), theme::RADIUS_XS, p);
                    if hand(resp).on_hover_text(lead.tip).clicked() {
                        pick = Some(CardPick::Lead);
                    }
                } else if !lead.tip.is_empty() {
                    resp.on_hover_text(lead.tip);
                }
                let dot = paint_text(
                    ui.painter(),
                    egui::pos2(lr.right() + 6.0, head.center().y),
                    egui::Align2::LEFT_CENTER,
                    "·",
                    font.clone(),
                    p.text3,
                );
                x = dot.right() + 6.0;
            }
            let title_avail = (free_right - x - 8.0).max(24.0);
            let t = paint_elided(
                ui.painter(),
                egui::pos2(x, head.center().y),
                &title,
                theme::medium(theme::FS_SMALL),
                p.text2,
                title_avail,
            );
            if files.iter().all(|f| f.counted) && free_right - t.right() > 72.0 {
                let (a, d) = files
                    .iter()
                    .fold((0, 0), |(a, d), f| (a + f.added, d + f.removed));
                let mut sx = t.right() + 8.0;
                if files.len() > 1 {
                    sx += paint_line_stats(
                        ui.painter(),
                        egui::pos2(sx, head.center().y),
                        a,
                        d,
                        &font,
                        p,
                    ) + 8.0;
                }
                if sx + 44.0 <= free_right {
                    let bar =
                        paint_diffstat(ui.painter(), egui::pos2(sx, head.center().y), a, d, p);
                    ui.interact(bar, id.with("minibarra"), Sense::hover())
                        .on_hover_text(format!("+{a} −{d} linhas"));
                }
            }
            let show_all_id = id.with("all-files");
            let show_all_files = temp_flag(ui, show_all_id);
            let mut paint_row = |ui: &mut Ui, k: usize, f: &TurnFile| {
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), CARD_ROW_H),
                    Sense::click(),
                );
                ax_btn(&resp, &format!("Ver o diff de {}", f.path));
                let h = anim(ui, id.with(("arquivo", k)), resp.hovered());
                let fill = if resp.is_pointer_button_down_on() {
                    p.border
                } else {
                    p.hover.gamma_multiply(h)
                };
                if fill.a() > 0 {
                    rect_fill(ui.painter(), r, CARD_ROW_RADIUS, fill);
                }
                let mark = marks.get(k).copied().flatten();
                match mark {
                    Some((letter, color, _)) => {
                        paint_text(
                            ui.painter(),
                            r.left_center() + Vec2::new(theme::TIMELINE_CHEVRON_X - 4.0, 0.0),
                            egui::Align2::CENTER_CENTER,
                            letter,
                            FontId::monospace(theme::MONO),
                            color,
                        );
                    }
                    None => paint_icon(
                        ui.painter(),
                        r.left_center() + Vec2::new(theme::TIMELINE_CHEVRON_X - 4.0, 0.0),
                        "📄",
                        theme::TIMELINE_ICON_SIZE,
                        p.text3.lerp_to_gamma(p.text2, h),
                    ),
                }
                let stats_w = if f.counted {
                    line_stats_width(ui.painter(), f.added, f.removed, &font) + 12.0
                } else {
                    0.0
                };
                let right = r.right() - 28.0;
                if f.counted {
                    paint_line_stats(
                        ui.painter(),
                        egui::pos2(right - stats_w + 12.0, r.center().y),
                        f.added,
                        f.removed,
                        &font,
                        p,
                    );
                }
                let max_w = (right - stats_w - (r.left() + CARD_TEXT_X)).max(40.0);
                let shown = fit_middle(ui.painter(), &f.path, &font, max_w);
                paint_text(
                    ui.painter(),
                    r.left_center() + Vec2::new(CARD_TEXT_X, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &shown,
                    font.clone(),
                    p.text2.lerp_to_gamma(p.ink, h),
                );
                paint_chevron(
                    ui.painter(),
                    egui::pos2(r.right() - 14.0, r.center().y),
                    0.0,
                    p.text3.gamma_multiply(0.4 + 0.6 * h),
                );
                focus_ring(ui, &resp, r, CARD_ROW_RADIUS, p);
                let tip = match mark {
                    Some((_, _, what)) => format!("{what}. Ver o diff no painel do projeto"),
                    None => "Ver o diff no painel do projeto".to_string(),
                };
                if hand(resp).on_hover_text(tip).clicked() {
                    pick = Some(CardPick::File(f.path.clone()));
                }
            };
            for (k, f) in files.iter().enumerate().take(CARD_FILES) {
                paint_row(ui, k, f);
            }
            if files.len() > CARD_FILES {
                eased_collapse(ui, id.with("mais-arquivos"), show_all_files, |ui| {
                    for (k, f) in files.iter().enumerate().skip(CARD_FILES) {
                        paint_row(ui, k, f);
                    }
                });
                ui.horizontal(|ui| {
                    ui.set_height(CARD_ROW_H);
                    ui.add_space(CARD_TEXT_X);
                    let lbl = if show_all_files {
                        "Mostrar menos".to_string()
                    } else {
                        format!(
                            "Mostrar mais {}",
                            plural(files.len() - CARD_FILES, "arquivo", "arquivos")
                        )
                    };
                    if text_link(ui, &lbl, theme::FS_SMALL, p).clicked() {
                        set_temp(ui.ctx(), show_all_id, !show_all_files);
                    }
                });
            }
            foot(ui);
        });
    if p.dark {
        let dr = diff_resp.response.rect;
        let inset = f32::from(theme::BLOCK_RADIUS);
        ui.painter().line_segment(
            [
                egui::pos2(dr.left() + inset, dr.top() + 1.0),
                egui::pos2(dr.right() - inset, dr.top() + 1.0),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(0x10)),
        );
    }
    pick
}

/// Quantos dos 5 quadradinhos da minibarra ficam verdes e quantos vermelhos.
pub(in crate::app) fn diffstat_blocks(added: usize, removed: usize) -> (usize, usize) {
    let total = added + removed;
    if total == 0 {
        return (0, 0);
    }
    let mut green = ((added as f64 / total as f64) * DIFFSTAT_BLOCKS as f64).round() as usize;
    if added > 0 && green == 0 {
        green = 1;
    }
    if removed > 0 && green == DIFFSTAT_BLOCKS {
        green -= 1;
    }
    (green, DIFFSTAT_BLOCKS - green)
}

pub(in crate::app) const DIFFSTAT_BLOCKS: usize = 5;

/// A minibarra do diff (verdes, vermelhos, o resto apagado); devolve onde ela ficou.
pub(in crate::app) fn paint_diffstat(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    added: usize,
    removed: usize,
    p: &Palette,
) -> egui::Rect {
    const SIDE: f32 = 7.0;
    const GAP: f32 = 2.0;
    let (green, red) = diffstat_blocks(added, removed);
    for k in 0..DIFFSTAT_BLOCKS {
        let c = if k < green {
            p.success
        } else if k < green + red {
            p.danger
        } else {
            p.border_strong
        };
        let r = egui::Rect::from_min_size(
            egui::pos2(
                left_center.x + k as f32 * (SIDE + GAP),
                left_center.y - SIDE / 2.0,
            ),
            Vec2::splat(SIDE),
        );
        rect_fill(painter, r, theme::RADIUS_XXS, c);
    }
    egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - SIDE / 2.0),
        Vec2::new(DIFFSTAT_BLOCKS as f32 * (SIDE + GAP) - GAP, SIDE),
    )
}

pub(in crate::app) type GitMark = (&'static str, Color32, &'static str);

/// "+12 −3" com as cores do diff; devolve a largura.
pub(in crate::app) fn paint_line_stats(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    added: usize,
    removed: usize,
    font: &FontId,
    p: &Palette,
) -> f32 {
    let a = paint_text(
        painter,
        left_center,
        egui::Align2::LEFT_CENTER,
        &format!("+{added}"),
        font.clone(),
        p.success,
    );
    let d = paint_text(
        painter,
        egui::pos2(a.right() + 4.0, left_center.y),
        egui::Align2::LEFT_CENTER,
        &format!("−{removed}"),
        font.clone(),
        p.danger,
    );
    d.right() - left_center.x
}

pub(in crate::app) fn line_stats_width(
    painter: &egui::Painter,
    added: usize,
    removed: usize,
    font: &FontId,
) -> f32 {
    plain_width(painter, &format!("+{added}"), font.clone())
        + 4.0
        + plain_width(painter, &format!("−{removed}"), font.clone())
}

pub(in crate::app) const TURN_BREAK_MS: u64 = 30 * 60 * 1000;

pub(in crate::app) fn turn_break(prev: Option<u64>, at: u64) -> bool {
    prev.is_some_and(|p| p > 0 && at.saturating_sub(p) >= TURN_BREAK_MS)
}

/// Dia no meio da conversa: o nome centrado entre duas linhas finas, com o respiro até o pedido.
pub(in crate::app) fn day_separator(ui: &mut Ui, label: &str, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
    );
    let half = g.size().x / 2.0 + 10.0;
    let y = r.center().y;
    ui.painter().hline(
        r.left()..=r.center().x - half,
        y,
        Stroke::new(1.0, p.border),
    );
    ui.painter().hline(
        r.center().x + half..=r.right(),
        y,
        Stroke::new(1.0, p.border),
    );
    ui.painter().galley(r.center() - g.size() / 2.0, g, p.text3);
    ui.add_space(theme::SPACE_S);
}

/// Custo somado da sessão, lido das linhas "Concluído: …, US$ 0,0615".
pub(in crate::app) fn session_cost(msgs: &[Msg]) -> f64 {
    msgs.iter()
        .filter_map(|m| match m {
            Msg::Status { text, .. } => text.split("US$ ").nth(1),
            _ => None,
        })
        .filter_map(|c| {
            c.split(|ch: char| !(ch.is_ascii_digit() || ch == ','))
                .next()
        })
        .filter_map(|n| {
            n.trim_end_matches(',')
                .replacen(',', ".", 1)
                .parse::<f64>()
                .ok()
        })
        .sum()
}

/// Tokens somados da sessão, lidos das linhas "Concluído: 12.345 tokens de entrada, 678 de saída".
pub(in crate::app) fn session_tokens(msgs: &[Msg]) -> u64 {
    fn before(text: &str, tail: &str) -> u64 {
        let Some(at) = text.find(tail) else { return 0 };
        let num = text[..at].rsplit(' ').next().unwrap_or("");
        if num.is_empty() || num.len() > 32 || !num.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return 0;
        }
        num.replace('.', "").parse().unwrap_or(0)
    }
    msgs.iter()
        .filter_map(|m| match m {
            Msg::Status { text, .. } => text.strip_prefix("Concluído: "),
            _ => None,
        })
        .map(|t| before(t, " tokens de entrada").saturating_add(before(t, " de saída")))
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
pub(in crate::app) fn header_info(msgs: &[Msg]) -> String {
    spend_label(session_tokens(msgs), session_cost(msgs))
}

pub(in crate::app) fn context_pct(used: u64, window: u64) -> u32 {
    if window == 0 {
        return 0;
    }
    ((used as f64 / window as f64) * 100.0)
        .clamp(0.0, 999.0)
        .round() as u32
}

/// Porcentagem da janela em que a compactação automática do Slim dispara (padrão sem overrides).
pub(in crate::app) fn auto_compact_pct(window: u64) -> u32 {
    effective_auto_compact_pct(
        window,
        &slim_core::context::CompactionPolicy::default(),
        None,
    )
}

/// Porcentagem efetiva da janela em que a compactação automática dispara, respeitando `[compaction]`
/// do `slim.toml` e o teto de janela suave (`soft_compaction_window_cap() == 185_000`) da Anthropic oficial.
pub(in crate::app) fn effective_auto_compact_pct(
    window: u64,
    policy: &slim_core::context::CompactionPolicy,
    provider: Option<slim_tui::api::LoginProvider>,
) -> u32 {
    if window == 0 || !policy.enabled {
        return 0;
    }
    let soft_window = if provider == Some(slim_tui::api::LoginProvider::Anthropic) {
        window.min(185_000)
    } else {
        window
    };
    let settings = policy.effective_settings_for_window(soft_window);
    let trigger = soft_window.saturating_sub(settings.reserve_tokens);
    context_pct(trigger, window)
}

/// Limiar de aviso (em %) ajustado abaixo de `auto_compact_pct` quando a compactação automática
/// dispara em ou abaixo de `CONTEXT_WARN_PCT` (ex.: Anthropic 1M ou `[compaction]` reduzido).
pub(in crate::app) fn context_warn_pct_for(auto_pct: u32) -> u32 {
    if auto_pct > 0 && auto_pct <= CONTEXT_WARN_PCT {
        auto_pct.saturating_sub(5).max(10)
    } else {
        CONTEXT_WARN_PCT
    }
}

pub(in crate::app) fn spend_label(tokens: u64, cost: f64) -> String {
    [
        (tokens > 0).then(|| fmt_tokens(tokens)),
        (cost > 0.0).then(|| format!("US$ {}", agent::decimal_br(cost, 2))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ·  ")
}

/// Diff de um passo de edição, montado da entrada: Edit, MultiEdit, Write e patches.
pub(in crate::app) fn edit_diff(name: &str, input: &str) -> Option<Vec<workspace::DiffLine>> {
    if !is_edit_tool(name) {
        return None;
    }
    let mut out = Vec::new();
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => {
            let text = |v: &serde_json::Value, k: &str| {
                v.get(k).and_then(|x| x.as_str()).map(str::to_owned)
            };
            let pairs: Vec<(String, String)> =
                if let (Some(old), Some(new)) = (text(&v, "old_string"), text(&v, "new_string")) {
                    vec![(old, new)]
                } else if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
                    edits
                        .iter()
                        .map(|e| {
                            (
                                text(e, "old_string").unwrap_or_default(),
                                text(e, "new_string").unwrap_or_default(),
                            )
                        })
                        .collect()
                } else if let Some(content) = text(&v, "content") {
                    vec![(String::new(), content)]
                } else {
                    return ["patch", "input"]
                        .iter()
                        .find_map(|k| text(&v, k))
                        .map(|t| patch_lines(&t))
                        .filter(|l| !l.is_empty());
                };
            for (k, (old, new)) in pairs.iter().enumerate() {
                if k > 0 {
                    out.push(diff_line(workspace::DiffKind::Hunk, ""));
                }
                out.extend(pair_diff(old, new));
            }
        }
        Err(_) => out = patch_lines(input),
    }
    (!out.is_empty()).then_some(out)
}

pub(in crate::app) fn diff_line(kind: workspace::DiffKind, text: &str) -> workspace::DiffLine {
    workspace::DiffLine {
        kind,
        old: None,
        new: None,
        text: text.to_string(),
        raw_hunk: None,
        highlights: Vec::new(),
        no_newline: false,
        crlf: false,
    }
}

pub(in crate::app) const EDIT_CONTEXT: usize = 2;

/// Antes e depois de um Edit: o começo e o fim iguais viram contexto (até `EDIT_CONTEXT` linhas).
pub(in crate::app) fn pair_diff(old: &str, new: &str) -> Vec<workspace::DiffLine> {
    use workspace::DiffKind;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut out: Vec<workspace::DiffLine> = a[head.saturating_sub(EDIT_CONTEXT)..head]
        .iter()
        .map(|l| diff_line(DiffKind::Same, l))
        .collect();
    out.extend(
        a[head..a.len() - tail]
            .iter()
            .map(|l| diff_line(DiffKind::Del, l)),
    );
    out.extend(
        b[head..b.len() - tail]
            .iter()
            .map(|l| diff_line(DiffKind::Add, l)),
    );
    out.extend(
        a[a.len() - tail..]
            .iter()
            .take(EDIT_CONTEXT)
            .map(|l| diff_line(DiffKind::Same, l)),
    );
    workspace::apply_word_diffs(&mut out);
    out
}

/// Linhas de um patch (formato unificado ou o do Codex, "*** Update File: …").
pub(in crate::app) fn patch_lines(t: &str) -> Vec<workspace::DiffLine> {
    use workspace::DiffKind;
    let mut out: Vec<workspace::DiffLine> = t
        .lines()
        .filter_map(|l| {
            if let Some(f) = ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|k| l.strip_prefix(k))
            {
                Some(diff_line(DiffKind::Hunk, f.trim()))
            } else if l.starts_with("@@") {
                Some(diff_line(
                    DiffKind::Hunk,
                    l.trim_start_matches('@').trim_end_matches('@').trim(),
                ))
            } else if l.starts_with("+++") || l.starts_with("---") || l.starts_with("***") {
                None
            } else if let Some(r) = l.strip_prefix('+') {
                Some(diff_line(DiffKind::Add, r))
            } else if let Some(r) = l.strip_prefix('-') {
                Some(diff_line(DiffKind::Del, r))
            } else {
                l.strip_prefix(' ').map(|r| diff_line(DiffKind::Same, r))
            }
        })
        .collect();
    workspace::apply_word_diffs(&mut out);
    out
}

/// Diff curto dentro da conversa: borda limpa, cabeçalho discreto e realce de sintaxe por extensão.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn inline_diff(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    lines: &[workspace::DiffLine],
    file: Option<&str>,
    stats: Option<(usize, usize)>,
    mut review: Option<(&mut review::ReviewState, u64, &str)>,
) -> bool {
    const ROW_H: f32 = 19.0;
    const MAX_H: f32 = 260.0;
    let font = FontId::monospace(theme::MONO_SMALL);
    let lang = file.map(|f| path_lang(Path::new(f))).unwrap_or("");
    let mut open_panel = false;
    let rev_ctx = file
        .zip(review.as_ref())
        .map(|(f, (_, sid, scope))| review::DiffReviewCtx {
            sid: *sid,
            scope,
            file: f,
            lines,
        });
    let (has_widgets, anchored_lines) = match (review.as_mut(), rev_ctx.as_ref()) {
        (Some((rev, _, _)), Some(ctx)) => rev.refresh_for(ctx),
        _ => (false, HashSet::new()),
    };
    block_frame(ui, p, |ui| {
        if let Some(f) = file {
            let (bar, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            ui.painter().hline(
                bar.x_range(),
                bar.bottom() - 0.5,
                Stroke::new(1.0, p.border),
            );
            let cap = FontId::proportional(theme::FS_CAPTION);
            let right_edge = child_in(
                ui,
                bar.shrink2(Vec2::new(6.0, 0.0)),
                Layout::right_to_left(Align::Center),
                |slot| {
                    slot.spacing_mut().item_spacing.x = 2.0;
                    if bar_icon(slot, "↗", "Ver no painel", p).clicked() {
                        open_panel = true;
                    }
                    if bar_icon(slot, "⧉", "Copiar diff", p).clicked() {
                        let plain: String = lines
                            .iter()
                            .map(|l| {
                                let pfx = match l.kind {
                                    workspace::DiffKind::Add => "+",
                                    workspace::DiffKind::Del => "-",
                                    _ => " ",
                                };
                                format!("{pfx}{}\n", l.text)
                            })
                            .collect();
                        slot.ctx().copy_text(plain);
                    }
                    slot.min_rect().left()
                },
            );
            let stats_w = stats
                .filter(|(a, d)| *a > 0 || *d > 0)
                .map_or(0.0, |(a, d)| {
                    line_stats_width(ui.painter(), a, d, &cap) + 14.0
                });
            let max_name = (right_edge - bar.left() - 14.0 - stats_w).max(48.0);
            let shown = fit_middle(ui.painter(), f, &font, max_name);
            let fr = paint_elided(
                ui.painter(),
                bar.left_center() + Vec2::new(10.0, 0.0),
                &shown,
                font.clone(),
                p.text2,
                max_name,
            );
            let name_resp = ui.interact(fr, id.with("file-open"), Sense::click());
            if name_resp.hovered() {
                ui.painter()
                    .hline(fr.x_range(), fr.bottom(), Stroke::new(1.0, p.text2));
            }
            if hand(name_resp)
                .on_hover_text("Abrir diff no painel")
                .clicked()
            {
                open_panel = true;
            }
            if let Some((a, d)) = stats.filter(|(a, d)| *a > 0 || *d > 0) {
                paint_line_stats(
                    ui.painter(),
                    egui::pos2(fr.right() + 8.0, bar.center().y),
                    a,
                    d,
                    &cap,
                    p,
                );
            }
        }
        let paint_lines = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(theme::SPACE_XS);
            let width = ui.available_width();
            let clip = ui.clip_rect().expand(ROW_H * 2.0);
            let num_font = FontId::monospace(theme::MONO_SMALL);
            for (idx, l) in lines.iter().enumerate() {
                let row_top = ui.cursor().top();
                if (!has_widgets || !anchored_lines.contains(&idx))
                    && (row_top > clip.bottom() || row_top + ROW_H < clip.top())
                {
                    ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
                    continue;
                }
                let (bg, mark, ink, mark_c) = diff_line_style(l.kind, p);
                let job = review::diff_line_job(l, lang, p, theme::MONO_SMALL, ink, f32::INFINITY);
                let galley = ui.painter().layout_job(job);
                let (r, row_resp) = ui.allocate_exact_size(
                    Vec2::new(width.max(54.0 + galley.size().x + 12.0), ROW_H),
                    Sense::hover(),
                );
                if bg.a() > 0 {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
                }
                if let (Some((rev, _, _)), Some(ctx)) = (review.as_mut(), rev_ctx.as_ref()) {
                    rev.paint_line_overlay(ui, p, ctx, (idx, r, row_resp.hovered()), width, true);
                }
                if let Some(ln) = l.new.or(l.old) {
                    paint_text(
                        ui.painter(),
                        egui::pos2(r.left() + 30.0, r.center().y),
                        egui::Align2::RIGHT_CENTER,
                        &ln.to_string(),
                        num_font.clone(),
                        p.text3.gamma_multiply(0.65),
                    );
                }
                paint_text(
                    ui.painter(),
                    egui::pos2(r.left() + 41.0, r.center().y),
                    egui::Align2::CENTER_CENTER,
                    mark,
                    font.clone(),
                    mark_c,
                );
                ui.painter().galley(
                    egui::pos2(r.left() + 52.0, r.center().y - galley.size().y / 2.0),
                    galley,
                    ink,
                );
            }
            ui.add_space(theme::SPACE_XS);
        };
        let natural_h = lines.len() as f32 * ROW_H + 8.0;
        if natural_h <= MAX_H {
            egui::ScrollArea::horizontal()
                .id_salt(id)
                .auto_shrink([false, true])
                .show(ui, paint_lines);
        } else {
            let max_h = if has_widgets { 360.0 } else { MAX_H };
            let out = egui::ScrollArea::both()
                .id_salt(id)
                .min_scrolled_height(MAX_H)
                .max_height(max_h)
                .auto_shrink([false, false])
                .show(ui, paint_lines);
            scroll_fades(ui, &out, p.code_bg);
        }
    });
    open_panel
}

#[derive(Clone, Copy)]
pub(in crate::app) struct OutputSpec<'a> {
    pub(in crate::app) label: Option<&'a str>,
    pub(in crate::app) text: &'a str,
    pub(in crate::app) lang: Option<&'a str>,
    pub(in crate::app) copy_text: &'a str,
    pub(in crate::app) action: Option<(&'a str, &'a str)>,
}

/// Bloco de saída de ferramenta com barra superior fina (zero sobreposição do botão Copiar).
pub(in crate::app) fn tool_output_box(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    spec: OutputSpec<'_>,
) -> (bool, bool) {
    let bare = spec.action.is_none() && spec.text.lines().nth(OUTPUT_BARE_LINES).is_none();
    let mut out = (false, false);
    let block = block_frame(ui, p, |ui| {
        let inner = OutputSpec {
            label: if bare { None } else { spec.label },
            ..spec
        };
        out = output_section(ui, p, id, inner);
    });
    if bare {
        floating_actions(ui, block, id.with("ações"), p.code_bg, |slot| {
            if bar_icon(slot, "⧉", "Copiar", p).clicked() {
                slot.ctx().copy_text(spec.copy_text.to_owned());
                out.0 = true;
            }
        });
    }
    out
}

pub(in crate::app) const OUTPUT_BARE_LINES: usize = 3;

/// Programa e retorno do Code Mode numa caixa só, com um fio entre os dois.
pub(in crate::app) fn codemode_box(
    ui: &mut Ui,
    p: &Palette,
    ids: (Id, Id),
    program: &str,
    result: Option<(&str, &str, &str)>,
) -> bool {
    let mut copied = false;
    block_frame(ui, p, |ui| {
        copied |= output_section(
            ui,
            p,
            ids.0,
            OutputSpec {
                label: Some("Programa · JS"),
                text: program,
                lang: Some("js"),
                copy_text: program,
                action: None,
            },
        )
        .0;
        if let Some((label, shown, raw)) = result {
            let (rule, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(rule, CornerRadius::ZERO, p.border);
            copied |= output_section(
                ui,
                p,
                ids.1,
                OutputSpec {
                    label: Some(label),
                    text: shown,
                    lang: None,
                    copy_text: raw,
                    action: None,
                },
            )
            .0;
        }
    });
    copied
}

/// A moldura dos blocos da conversa (código, saída): fundo de código, borda e o raio dos blocos.
pub(in crate::app) fn block_frame(
    ui: &mut Ui,
    p: &Palette,
    add: impl FnOnce(&mut Ui),
) -> egui::Rect {
    block_frame_styled(ui, p, false, add)
}

/// Variante de `block_frame` adaptada ao papel de parede/shader (`rich_bg`).
pub(in crate::app) fn block_frame_styled(
    ui: &mut Ui,
    p: &Palette,
    rich_bg: bool,
    add: impl FnOnce(&mut Ui),
) -> egui::Rect {
    let surface = theme::adaptive_surface(p, theme::SurfaceRole::CodeBlock, rich_bg, None);
    card(
        ui,
        surface.fill,
        surface.stroke,
        theme::BLOCK_RADIUS,
        Margin::ZERO,
        |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        },
    )
    .response
    .rect
}

/// Botões de um bloco sem barra: flutuam no canto de cima, à direita.
pub(in crate::app) fn floating_actions(
    ui: &mut Ui,
    block: egui::Rect,
    id: Id,
    fill: Color32,
    add: impl FnOnce(&mut Ui),
) {
    let strip = egui::Rect::from_min_max(
        block.left_top() + Vec2::splat(theme::SPACE_XS),
        egui::pos2(
            block.right() - theme::SPACE_XS,
            block.top() + theme::SPACE_XS + CODE_BAR_H,
        ),
    );
    let focus_inside = ui
        .memory(|m| m.focused())
        .and_then(|f| ui.ctx().read_response(f))
        .is_some_and(|r| strip.contains(r.rect.center()));
    let t = anim(ui, id, ui.rect_contains_pointer(block) || focus_inside);
    let back = ui.painter().add(egui::Shape::Noop);
    let bg_rect = child_in(ui, strip, Layout::right_to_left(Align::Center), |slot| {
        slot.multiply_opacity(t);
        slot.spacing_mut().item_spacing.x = theme::SPACE_XXS;
        add(slot);
        slot.min_rect()
    });
    if t > 0.0 {
        ui.painter().set(
            back,
            egui::Shape::rect_filled(
                bg_rect,
                CornerRadius::same(theme::RADIUS_S),
                fill.gamma_multiply(t),
            ),
        );
    }
}

/// Uma seção de saída: a barra (rótulo e botões), quando `label` vem, e o texto.
pub(in crate::app) fn output_section(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    spec: OutputSpec<'_>,
) -> (bool, bool) {
    let OutputSpec {
        label,
        text,
        lang,
        copy_text,
        action,
    } = spec;
    let (mut copied, mut acted) = (false, false);
    let wrap_id = id.with("wrap");
    let mut wrap = temp_flag(ui, wrap_id);
    let total_lines = text.lines().count().max(1);
    if let Some(label) = label {
        let title = if total_lines > 1 {
            format!("{label} · {total_lines} linhas")
        } else {
            label.to_string()
        };
        code_bar(ui, p, &title, None, p.text3, |slot, room| {
            if bar_icon(slot, "⧉", "Copiar", p).clicked() {
                slot.ctx().copy_text(copy_text.to_owned());
                copied = true;
            }
            let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
            wrap = code_wrap_toggle(
                slot,
                p,
                wrap_id,
                wrap,
                longest,
                theme::MONO_SMALL,
                24.0,
                room,
            );
            if let Some((glyph, act_label)) = action
                && bar_icon(slot, glyph, act_label, p).clicked()
            {
                acted = true;
            }
        });
    }
    let job = match lang.filter(|l| !l.is_empty()) {
        Some(l) => code_job_sized(text, l, p, theme::MONO_SMALL, p.ink),
        None => {
            let mut fmt = egui::TextFormat::simple(FontId::monospace(theme::MONO_SMALL), p.ink);
            fmt.line_height = Some(theme::MONO_SMALL * 1.48);
            egui::text::LayoutJob::single_section(text.to_owned(), fmt)
        }
    };
    let paint_body = |ui: &mut Ui, mut job: egui::text::LayoutJob| {
        egui::Frame::new()
            .inner_margin(BLOCK_MARGIN)
            .show(ui, |ui| {
                if wrap {
                    job.wrap.max_width = ui.available_width();
                    ui.add(egui::Label::new(job).wrap().selectable(true));
                } else {
                    ui.add(egui::Label::new(job).extend().selectable(true));
                }
            });
    };
    let est_h = total_lines as f32 * 18.0 + 18.0;
    if est_h <= 220.0 {
        if wrap {
            paint_body(ui, job);
        } else {
            egui::ScrollArea::horizontal()
                .id_salt(id.with("h"))
                .auto_shrink([false, true])
                .show(ui, |ui| paint_body(ui, job));
        }
    } else {
        let out = egui::ScrollArea::both()
            .id_salt(id.with("vh"))
            .min_scrolled_height(220.0)
            .max_height(220.0)
            .auto_shrink([false, false])
            .show(ui, |ui| paint_body(ui, job));
        scroll_fades(ui, &out, p.code_bg);
    }
    (copied, acted)
}

pub(in crate::app) fn is_trivial_edit_output(output: &str) -> bool {
    let t = output.trim();
    if t.is_empty() || t.lines().count() > 2 {
        return false;
    }
    let low = t.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "ok" | "done" | "applied" | "updated" | "success" | "null"
    ) || ["patched ", "edited ", "wrote ", "successfully "]
        .iter()
        .any(|p| low.starts_with(p))
}

pub(in crate::app) fn codemode_result(
    output: Option<&str>,
    is_error: bool,
) -> Option<(&'static str, &str, &str)> {
    let raw = output.filter(|o| !o.trim().is_empty())?;
    Some(if is_error {
        ("Erro", codemode_clean_failure(raw), raw)
    } else {
        ("Retorno", raw, raw)
    })
}

pub(in crate::app) fn codemode_clean_failure(output: &str) -> &str {
    let trimmed = output.trim();
    if let Some((first, rest)) = trimmed.split_once('\n')
        && (first.starts_with("codemode failed after ")
            || first.starts_with("batch_code failed after "))
        && !rest.trim().is_empty()
    {
        return rest.trim();
    }
    trimmed
}

/// Extrai comando (e `cwd` opcional) de uma chamada de shell/bash.
pub(in crate::app) fn shell_input_parts(input: &str) -> Option<(String, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| v.get(*k)?.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    Some((pick(&["command", "cmd"])?, pick(&["cwd", "workdir"])))
}

/// Extrai caminho (e faixa de linhas opcional) de uma chamada de leitura de arquivo.
pub(in crate::app) fn read_input_parts(input: &str) -> Option<(String, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let path = ["file_path", "path"]
        .iter()
        .find_map(|k| v.get(*k)?.as_str())?
        .trim()
        .to_string();
    if path.is_empty() {
        return None;
    }
    let start = ["offset", "start_line", "line"]
        .iter()
        .find_map(|k| v.get(*k)?.as_u64());
    let limit = v.get("limit").and_then(|x| x.as_u64());
    let end = v
        .get("end_line")
        .and_then(|x| x.as_u64())
        .or_else(|| match (start, limit) {
            (Some(s), Some(l)) if l > 0 => Some(s.saturating_add(l).saturating_sub(1)),
            _ => None,
        });
    let range = match (start, end) {
        (Some(s), Some(e)) if e >= s => Some(format!("L{s}–{e}")),
        (Some(s), _) => Some(format!("L{s}+")),
        _ => None,
    };
    Some((path, range))
}

fn sync_think_stream_md<'a>(
    slot: &'a mut Option<super::ThinkStreamMdState>,
    sid: u64,
    msg_idx: usize,
    trimmed: &str,
) -> &'a super::ThinkStreamMdState {
    let sig = fast_msg_sig(trimmed);
    let reset = slot.as_ref().is_none_or(|s| {
        s.sid != sid
            || s.msg_idx != msg_idx
            || trimmed.len() < s.last_len
            || s.stable_bytes > trimmed.len()
            || !trimmed.is_char_boundary(s.stable_bytes)
    });
    if reset {
        *slot = Some(super::ThinkStreamMdState {
            sid,
            msg_idx,
            ..Default::default()
        });
    }
    let state = slot.as_mut().expect("think stream state initialized");
    if !reset && state.last_len == trimmed.len() && state.last_sig == sig {
        return state;
    }
    let tail = &trimmed[state.stable_bytes..];
    let split = find_stable_md_split(tail);
    if split > 0 {
        state.stable_blocks.extend(md_blocks(&tail[..split]));
        state.stable_bytes += split;
    }
    state.tail_blocks = md_blocks(&trimmed[state.stable_bytes..]);
    state.last_len = trimmed.len();
    state.last_sig = sig;
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_group_cache_updates_on_output_or_ended_ms_without_scanning_full_input() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);

        let mid_a = format!("{}_tail_0123456789abcd", "a".repeat(2048));
        let mid_b = format!("{}_tail_0123456789abcd", "b".repeat(2048));
        let mut steps = vec![Msg::Tool {
            id: "t1".into(),
            name: "Write".into(),
            input: format!(r#"{{"file_path":"src/a.rs","content":"{mid_a}"}}"#),
            output: None,
            is_error: false,
            started_ms: 10,
            ended_ms: 0,
        }];

        // Collapsed work_group does zero work_group_cache hashing.
        let ctx = crate::app::tests::headless();
        let _ = crate::app::tests::run_frame(&ctx, 0.0, |ui| {
            let mut job_out = None;
            app.work_group(
                ui,
                sid,
                0,
                &steps,
                false,
                false,
                false,
                theme::CHAT_COMFY,
                100,
                None,
                None,
                &mut job_out,
            );
        });
        assert!(
            app.work_group_cache.is_empty(),
            "collapsed work_group must not populate work_group_cache"
        );

        let key = (sid, 0, steps.len(), true, false, 0);
        app.work_group_layout(sid, 0, &steps, true, false, 0);
        let sig1 = app.work_group_cache[&key].0;

        // Mutating middle bytes outside the 16-byte prefix/suffix sample keeps the same sig.
        if let Msg::Tool { input, .. } = &mut steps[0] {
            *input = format!(r#"{{"file_path":"src/a.rs","content":"{mid_b}"}}"#);
        }
        app.work_group_layout(sid, 0, &steps, true, false, 0);
        let sig_mid = app.work_group_cache[&key].0;
        assert_eq!(sig_mid, sig1, "middle input bytes must not be scanned");

        // Mutating output updates work_group_cache signature.
        if let Msg::Tool { output, .. } = &mut steps[0] {
            *output = Some("ok".into());
        }
        app.work_group_layout(sid, 0, &steps, true, false, 0);
        let sig2 = app.work_group_cache[&key].0;
        assert_ne!(sig2, sig1, "output mutation must update work_group_cache");

        // Mutating ended_ms (0 -> non-zero) updates work_group_cache signature.
        if let Msg::Tool { ended_ms, .. } = &mut steps[0] {
            *ended_ms = 25;
        }
        app.work_group_layout(sid, 0, &steps, true, false, 0);
        let sig3 = app.work_group_cache[&key].0;
        assert_ne!(sig3, sig2, "ended_ms mutation must update work_group_cache");
    }

    #[test]
    fn incremental_thinking_md_matches_full_parse() {
        let full = "Primeiro parágrafo com **negrito**.\n\n- item 1\n- item 2\n\n```rust\nlet x = 1;\n```\n\nParágrafo final.";
        let mut slot = None;
        for end in 1..=full.len() {
            if !full.is_char_boundary(end) {
                continue;
            }
            let prefix = full[..end].trim();
            let state = sync_think_stream_md(&mut slot, 1, 0, prefix);
            let expected = md_blocks(prefix);
            let combined: Vec<&MdBlock> = state
                .stable_blocks
                .iter()
                .chain(state.tail_blocks.iter())
                .collect();
            let expected_refs: Vec<&MdBlock> = expected.iter().collect();
            assert_eq!(
                combined, expected_refs,
                "incremental thinking blocks diverged at byte {end}"
            );
        }
        let state = slot.as_ref().unwrap();
        assert!(
            state.stable_bytes > 0 && !state.stable_blocks.is_empty(),
            "expected stable prefix blocks to advance across blank lines"
        );
    }
}
