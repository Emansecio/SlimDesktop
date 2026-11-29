use super::*;

/// Largura da coluna a partir da qual o cabeçalho do subagente em foco mostra tudo (selo de
/// estado, tokens, título inteiro da conversa); abaixo dela, só o essencial.
pub(super) const DETAIL_ROOMY_W: f32 = 520.0;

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
    c: egui::Pos2,
    status: SubagentStatus,
    p: &Palette,
    reduce: bool,
) {
    if status == SubagentStatus::Running && !reduce {
        spinner(ui, c, 4.2, p.accent);
        return;
    }
    let painter = ui.painter().clone();
    paint_status_glyph(
        ui,
        &painter,
        c,
        status,
        subagent_status_style(status, p).0,
        false,
    );
}

/// O desenho de cada estado na cor dada (para esmaecer na troca de estado). `pulse` põe o anel
/// "ao vivo" em volta do ponto de quem roda (some sozinho com "Reduzir animações").
fn paint_status_glyph(
    ui: &Ui,
    painter: &egui::Painter,
    c: egui::Pos2,
    status: SubagentStatus,
    color: Color32,
    pulse: bool,
) {
    match status {
        SubagentStatus::Running => {
            painter.circle_filled(c, 3.2, color);
            if pulse {
                swarm_panel::paint_live_pulse(ui, painter, c, 3.2, color);
            }
        }
        SubagentStatus::Queued => {
            painter.circle_stroke(c, 3.2, Stroke::new(1.2, color));
        }
        SubagentStatus::Paused => paint_pause_bars(painter, c, 4.0, color),
        SubagentStatus::Completed => paint_icon(painter, c, "ok", 12.0, color),
        SubagentStatus::Cancelled => paint_icon(painter, c, "✕", 10.5, color),
        SubagentStatus::Failed => paint_icon(painter, c, "fail", 12.0, color),
    }
}

/// Duas barrinhas verticais de pausa, `h` de meia altura.
fn paint_pause_bars(painter: &egui::Painter, c: egui::Pos2, h: f32, color: Color32) {
    for dx in [-1.8, 1.8] {
        painter.line_segment(
            [egui::pos2(c.x + dx, c.y - h), egui::pos2(c.x + dx, c.y + h)],
            Stroke::new(1.5, color),
        );
    }
}

/// Linha do subagente na aba do painel direito: compacta quando terminou, com a atividade ao
/// vivo embaixo enquanto trabalha.
const SUB_ROW_H: f32 = 26.0;
const SUB_ROW_LIVE_H: f32 = 42.0;
/// Centro do ícone de estado e começo da coluna de texto (nome e atividade alinhados nela),
/// com folga para o anel do pulso não encostar no nome.
const SUB_ICON_X: f32 = 12.0;
pub(super) const SUB_TEXT_X: f32 = 27.0;
/// Botões rápidos (pausar/retomar, cancelar) que aparecem ao passar o mouse.
const SUB_ACT_BTN: f32 = 20.0;
/// Depois de terminar, o ✓ fica verde por este tempo (s) e então assenta no neutro em `SUB_SETTLE_S`.
const SUB_HOLD_S: f32 = 0.5;
const SUB_SETTLE_S: f32 = 1.2;
/// O halo verde em volta do ✓ logo que o subagente termina.
const SUB_GLOW_S: f32 = 0.7;

/// "2 na fila" enquanto há mensagens esperando um subagente ativo.
pub(super) fn queue_note(sub: &SubagentInfo) -> Option<String> {
    (sub.status.is_active() && sub.queued_messages > 0)
        .then(|| format!("{} na fila", sub.queued_messages))
}

use crate::fmt::{compact_secs, compact_tokens_short};

/// Duração legível de um passo do subagente: omite `0 ms` (leituras instantâneas/cacheadas),
/// mostra `ms` abaixo de 1 s e `fmt_ms` acima; passos rodando exibem tempo ao vivo a partir de 1 s.
pub(super) fn subagent_step_duration(
    step: &crate::slim::SubagentStep,
    sub_elapsed_ms: u64,
    sub_active: bool,
) -> String {
    if step.running {
        if sub_active {
            let live_ms = sub_elapsed_ms.saturating_sub(step.started_elapsed_ms);
            if live_ms >= 1000 {
                return fmt_ms(live_ms);
            }
        }
        return String::new();
    }
    match step.duration_ms {
        0 => String::new(),
        1..=999 => format!("{} ms", step.duration_ms),
        ms => fmt_ms(ms),
    }
}

/// Verbo legível em PT-BR e alvo limpo de uma linha de passo do subagente.
pub(super) fn subagent_step_parts(step: &crate::slim::SubagentStep) -> (&str, &str) {
    let kind = ToolKind::from_name(&step.name);
    let verb = if step.running {
        kind.running_verb()
    } else {
        kind.verb()
    }
    .unwrap_or(&step.name);
    let target = step.target.lines().next().unwrap_or("").trim();
    (verb, target)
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

/// Agrupa sequências de 2+ passos concluídos e sem erro de exploração (`Read`/`Search`/`CodeIntel`)
/// numa única linha resumida, mantendo passos em andamento, erros, edições e comandos visíveis.
pub(super) fn group_subagent_steps(steps: &[crate::slim::SubagentStep]) -> Vec<SubagentTimelineItem> {
    let is_foldable = |s: &crate::slim::SubagentStep| {
        !s.running && !s.is_error && ToolKind::from_name(&s.name).is_explore()
    };
    let mut out = Vec::with_capacity(steps.len());
    let mut i = 0;
    while i < steps.len() {
        if is_foldable(&steps[i]) {
            let start = i;
            let mut reads = 0usize;
            let mut searches = 0usize;
            let mut analyses = 0usize;
            while i < steps.len() && is_foldable(&steps[i]) {
                match ToolKind::from_name(&steps[i].name) {
                    ToolKind::Read => reads += 1,
                    ToolKind::Search => searches += 1,
                    ToolKind::CodeIntel => analyses += 1,
                    _ => {}
                }
                i += 1;
            }
            let len = i - start;
            if len >= 2 {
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
                let summary = parts.join(" · ");
                out.push(SubagentTimelineItem::ExploreGroup {
                    start,
                    len,
                    summary,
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

/// Desenha uma única linha de passo do subagente (clicável se houver `preview`; mostra `preview`
/// ao vivo inline enquanto o passo está rodando).
pub(super) fn paint_subagent_step_row(
    ui: &mut Ui,
    id_salt: Id,
    step: &crate::slim::SubagentStep,
    sub: &SubagentInfo,
    indent: f32,
    p: &Palette,
    reduce: bool,
) {
    let sub_elapsed_ms = sub.elapsed_ms;
    let sub_active = sub.status.is_active();
    let has_preview = !step.preview.trim().is_empty();
    let open_id = id_salt.with(("step-open", &step.id));
    let expanded = has_preview && ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let sense = if has_preview && !step.running {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), sense);
    if has_preview && !step.running {
        let h = anim(ui, open_id.with("h"), resp.hovered());
        if h > 0.0 {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(theme::ROW_RADIUS),
                p.hover.gamma_multiply(h),
            );
        }
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Mostrar prévia da saída")
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(open_id, !expanded));
        }
    }
    let ic_pos = egui::pos2(r.left() + 8.0 + indent, r.center().y);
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
    let dur = subagent_step_duration(step, sub_elapsed_ms, sub_active);
    let mut right_edge = r.right() - 4.0;
    if has_preview && !step.running {
        let chev_c = egui::pos2(right_edge - 6.0, r.center().y);
        paint_chevron(
            ui.painter(),
            chev_c,
            if expanded { 1.0 } else { 0.0 },
            p.text3,
        );
        right_edge -= 14.0;
    }
    if !dur.is_empty() {
        let dg = ui.painter().layout_no_wrap(
            dur,
            FontId::proportional(theme::FS_CAPTION),
            p.text3,
        );
        right_edge -= dg.size().x;
        ui.painter().galley(
            egui::pos2(right_edge, r.center().y - dg.size().y / 2.0),
            dg,
            p.text3,
        );
        right_edge -= 8.0;
    }
    let (verb, target) = subagent_step_parts(step);
    let text_x = r.left() + 22.0 + indent;
    let avail = (right_edge - text_x).max(0.0);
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
        egui::pos2(text_x, r.center().y),
        verb,
        verb_font,
        verb_color,
        avail,
    );
    if !target.is_empty() {
        let target_x = vr.right() + 6.0;
        let target_w = (right_edge - target_x).max(0.0);
        if target_w > 16.0 {
            paint_elided(
                ui.painter(),
                egui::pos2(target_x, r.center().y),
                target,
                FontId::proportional(theme::FS_SMALL),
                if step.is_error { p.danger } else { p.text3 },
                target_w,
            );
        }
    }
    if has_preview && (step.running || expanded) {
        ui.horizontal(|ui| {
            ui.add_space(22.0 + indent);
            let fr = egui::Frame::new()
                .fill(p.code_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(step.preview.trim())
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(if step.is_error { p.danger } else { p.text3 }),
                        )
                        .wrap(),
                    );
                })
                .response
                .rect;
            ui.painter().vline(
                fr.left() + 1.5,
                (fr.top() + 3.0)..=(fr.bottom() - 3.0),
                Stroke::new(
                    2.0,
                    if step.running {
                        p.accent.gamma_multiply(0.6)
                    } else {
                        p.border_strong
                    },
                ),
            );
        });
    }
}

/// Desenha a linha do tempo agrupada dos passos de um subagente (reutilizada tanto na visão
/// focada quanto ao expandir o subagente inline na conversa principal).
pub(super) fn paint_subagent_steps_list(
    ui: &mut Ui,
    id_salt: Id,
    sub: &SubagentInfo,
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
                let open = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(false);
                let open_anim = anim(ui, gid.with("anim"), open);
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 22.0),
                    Sense::click(),
                );
                let h = anim(ui, gid.with("hover"), resp.hovered());
                if h > 0.0 {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(theme::ROW_RADIUS),
                        p.hover.gamma_multiply(h),
                    );
                }
                paint_chevron(
                    ui.painter(),
                    egui::pos2(r.left() + 8.0, r.center().y),
                    open_anim,
                    p.text3.lerp_to_gamma(p.ink, h),
                );
                let label = format!("Explorou · {summary}");
                paint_elided(
                    ui.painter(),
                    egui::pos2(r.left() + 22.0, r.center().y),
                    &label,
                    FontId::proportional(theme::FS_SMALL),
                    p.text2.lerp_to_gamma(p.ink, h),
                    (r.width() - 28.0).max(0.0),
                );
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if open {
                        "Recolher passos de exploração"
                    } else {
                        "Ver cada arquivo lido ou busca feita"
                    })
                    .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(gid, !open));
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

/// Bloco de raciocínio ao vivo do subagente (com shimmer e prévia `thinking_tail`, expansível
/// para ler o pensamento inteiro).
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
    let expanded = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let can_expand = !thought.is_empty();
    let header_resp = ui
        .horizontal(|ui| {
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
                ui.label(
                    RichText::new("Raciocínio")
                        .size(theme::FS_SMALL)
                        .color(p.text3),
                );
            }
            if can_expand {
                let lbl = if expanded { "ocultar" } else { "ver tudo" };
                if text_link(ui, lbl, theme::FS_CAPTION, p).clicked() {
                    ui.data_mut(|d| d.insert_temp(open_id, !expanded));
                }
            }
        })
        .response;
    let _ = header_resp;
    if !thought.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            let body = if expanded {
                thought.to_string()
            } else {
                thinking_tail(thought, 240).0
            };
            let fr = egui::Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(body)
                                .size(theme::FS_SMALL)
                                .color(if sub.thinking { p.text2 } else { p.text3 }),
                        )
                        .wrap()
                        .selectable(expanded),
                    );
                })
                .response
                .rect;
            ui.painter().vline(
                fr.left() + 1.5,
                (fr.top() + 4.0)..=(fr.bottom() - 4.0),
                Stroke::new(
                    2.0,
                    if sub.thinking {
                        p.accent.gamma_multiply(0.55)
                    } else {
                        p.border_strong
                    },
                ),
            );
        });
    }
}

/// O que vai à direita do papel: o tempo enquanto roda; ao terminar, a duração ou, sem ela, os passos.
pub(super) fn subagent_meta(sub: &SubagentInfo) -> String {
    if sub.status.is_active() || sub.elapsed_ms >= 1000 {
        compact_secs(sub.elapsed_ms / 1000)
    } else {
        plural(sub.steps.len(), "passo", "passos")
    }
}

pub(super) fn short_model_badge(model: &str) -> &str {
    let tail = model.rsplit('/').next().unwrap_or(model);
    tail.split(':').next().unwrap_or(tail)
}

pub(super) fn subagent_row_meta(sub: &SubagentInfo) -> String {
    let mut parts = vec![subagent_meta(sub)];
    let total_tok = sub.input_tokens.saturating_add(sub.output_tokens);
    if total_tok > 0 {
        parts.push(compact_tokens_short(total_tok));
    }
    if sub.cache_read_tokens > 0 && sub.input_tokens > 0 {
        let pct =
            ((u128::from(sub.cache_read_tokens) * 100) / u128::from(sub.input_tokens)).min(100);
        parts.push(format!("{pct}% cache"));
    }
    if let Some(m) = sub
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        parts.push(short_model_badge(m).to_string());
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

/// Resumo do grupo para o topo da aba: "3 subagentes · 1 rodando · 1 pausado".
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

/// Estado anterior e há quanto tempo (s) o subagente passou ao estado atual. Na primeira vez
/// que aparece não há transição: quem abre o app não vê o ✓ de algo que acabou há horas.
pub(super) fn status_transition(
    ctx: &egui::Context,
    id: Id,
    cur: SubagentStatus,
) -> (SubagentStatus, f32) {
    let now = ctx.input(|i| i.time);
    match ctx.data(|d| d.get_temp::<(SubagentStatus, SubagentStatus, f64)>(id)) {
        Some((from, to, since)) if to == cur => (from, (now - since) as f32),
        Some((_, to, _)) => {
            ctx.data_mut(|d| d.insert_temp(id, (to, cur, now)));
            (to, 0.0)
        }
        None => {
            ctx.data_mut(|d| d.insert_temp(id, (cur, cur, f64::NEG_INFINITY)));
            (cur, f32::INFINITY)
        }
    }
}

/// A cor do estado; o ✓ começa verde e vai ao neutro conforme `settle` vai de 0 a 1.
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

/// Mini botão de ação da linha. Só recebe clique quando `live` (linha com o mouse ou o foco);
/// fora disso apenas esmaece junto com `alpha`.
#[allow(clippy::too_many_arguments)]
pub(super) fn sub_action_button(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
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
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS_S),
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
        SubAct::Pause => paint_pause_bars(painter, c, 3.5, color),
        SubAct::Resume => {
            let pts = vec![
                c + Vec2::new(-2.5, -4.0),
                c + Vec2::new(4.0, 0.0),
                c + Vec2::new(-2.5, 4.0),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        SubAct::Cancel => paint_icon(painter, c, "✕", 10.5, color),
    }
    let Some(resp) = resp else { return false };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    focus_ring(ui, &resp, rect, theme::RADIUS_S, p);
    resp.on_hover_text(tip).clicked()
}

/// O clique numa linha de subagente: abrir, ou uma das ações rápidas.
pub(super) struct SubRowOut {
    pub(super) open: bool,
    pub(super) act: Option<SubAct>,
}

/// Uma linha de subagente. Nasce crescendo, troca de altura suavemente entre o formato ao vivo
/// (2 linhas) e o compacto, e esmaece o ícone de um estado para o outro.
pub(super) fn sub_row(
    ui: &mut Ui,
    sid: u64,
    sub: &SubagentInfo,
    selected: bool,
    p: &Palette,
) -> SubRowOut {
    let key = Id::unique(("sub-row", sid, sub.id.as_str()));
    let reduce = motion(ui.ctx(), 1.0) <= 0.0;
    let born = swarm_panel::appear(ui, key.with("born"), theme::MOTION_PAGE);
    let line = subagent_now_line(sub);
    // A frase some junto com a altura quando o subagente termina, em vez de sumir de uma vez.
    let shown_line = match &line {
        Some(l) => {
            ui.data_mut(|d| d.insert_temp(key.with("line"), l.clone()));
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
    let row = egui::Rect::from_min_size(alloc.min, Vec2::new(width, full_h));
    let mut painter = ui.painter_at(alloc);
    if born < 1.0 {
        painter.multiply_opacity(born);
    }
    let pill = row;
    let live = sub.status.is_active();
    let act_ids = [key.with("act-0"), key.with("act-1")];
    let act_focus = ui.memory(|m| act_ids.iter().any(|id| m.has_focus(*id)));
    let hot = ui.rect_contains_pointer(alloc) || resp.has_focus() || act_focus;
    let h = anim(ui, key.with("hover"), hot);
    let sel_t = anim(ui, key.with("sel"), selected);
    if sel_t > 0.0 {
        painter.rect_filled(
            pill,
            CornerRadius::same(theme::ROW_RADIUS),
            p.highlight.gamma_multiply(sel_t),
        );
    }
    if h * (1.0 - sel_t) > 0.0 {
        painter.rect_filled(
            pill,
            CornerRadius::same(theme::ROW_RADIUS),
            p.hover.gamma_multiply(h * (1.0 - sel_t)),
        );
    }

    // Ícone do estado: esmaece do anterior para o atual; ao concluir, brilha verde e assenta.
    let y1 = row.top() + SUB_ROW_H / 2.0;
    let icon_c = egui::pos2(pill.left() + SUB_ICON_X, y1);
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
        painter.circle_filled(
            icon_c,
            6.0 + 3.0 * (1.0 - g),
            p.success.gamma_multiply(0.22 * g),
        );
    }
    if blend < 1.0 && from != sub.status {
        paint_status_glyph(
            ui,
            &painter,
            icon_c,
            from,
            subagent_tone(from, 1.0, p).gamma_multiply(1.0 - blend),
            false,
        );
    }
    paint_status_glyph(
        ui,
        &painter,
        icon_c,
        sub.status,
        subagent_tone(sub.status, settle, p).gamma_multiply(blend),
        true,
    );

    // À direita: o tempo; com o mouse (ou o foco) nas ativas, dá lugar a pausar/retomar e cancelar.
    let act_t = anim(ui, key.with("act"), hot && live);
    let cancel_r = egui::Rect::from_center_size(
        egui::pos2(pill.right() - 4.0 - SUB_ACT_BTN / 2.0, y1),
        Vec2::splat(SUB_ACT_BTN),
    );
    let toggle_r = cancel_r.translate(Vec2::new(-(SUB_ACT_BTN + 2.0), 0.0));
    let meta_g = painter.layout_no_wrap(
        subagent_row_meta(sub),
        FontId::proportional(theme::FS_CAPTION),
        Color32::PLACEHOLDER,
    );
    let meta_x = pill.right() - 8.0 - meta_g.size().x;
    if act_t < 1.0 {
        painter.galley(
            egui::pos2(meta_x, y1 - meta_g.size().y / 2.0),
            meta_g,
            p.text3.gamma_multiply(1.0 - act_t),
        );
    }
    let mut act = None;
    if act_t > 0.0 && live {
        let first = if sub.status == SubagentStatus::Paused {
            SubAct::Resume
        } else {
            SubAct::Pause
        };
        if sub_action_button(ui, &painter, toggle_r, act_ids[0], first, act_t, hot, p) {
            act = Some(first);
        }
        if sub_action_button(
            ui,
            &painter,
            cancel_r,
            act_ids[1],
            SubAct::Cancel,
            act_t,
            hot,
            p,
        ) {
            act = Some(SubAct::Cancel);
        }
    }
    let right = meta_x + (toggle_r.left() - meta_x).min(0.0) * act_t;

    // Hierarquia: o nome de quem trabalha em tinta cheia e peso médio; a atividade e os números
    // um degrau abaixo (cinza, menor). Quem terminou recua para o tom secundário, peso normal.
    let title_x = pill.left() + SUB_TEXT_X;
    let (title_font, title_c) = if live || selected {
        (theme::medium(theme::FS_SMALL), p.ink)
    } else {
        (
            FontId::proportional(theme::FS_SMALL),
            p.text2.lerp_to_gamma(p.ink, h),
        )
    };
    paint_elided(
        &painter,
        egui::pos2(title_x, y1),
        &sub.role,
        title_font,
        title_c,
        (right - title_x - 6.0).max(0.0),
    );

    // Segunda linha: o que ele faz agora. Aparece e some junto com a altura extra da linha.
    let a2 = ((full_h - SUB_ROW_H) / (SUB_ROW_LIVE_H - SUB_ROW_H)).clamp(0.0, 1.0);
    if a2 > 0.0
        && let Some(text) = &shown_line
    {
        let y2 = row.top() + SUB_ROW_H + 4.0;
        let font = FontId::proportional(theme::FS_CAPTION);
        let mut right2 = pill.right() - 8.0;
        if let Some(q) = queue_note(sub) {
            let g = painter.layout_no_wrap(q, font.clone(), Color32::PLACEHOLDER);
            right2 -= g.size().x;
            painter.galley(
                egui::pos2(right2, y2 - g.size().y / 2.0),
                g,
                p.text3.gamma_multiply(a2),
            );
            right2 -= 8.0;
        }
        let paused_t = anim(ui, key.with("paused"), sub.status == SubagentStatus::Paused);
        let c = p
            .text3
            .lerp_to_gamma(p.warning, 0.75 * paused_t)
            .gamma_multiply(a2);
        paint_elided(
            &painter,
            egui::pos2(title_x, y2),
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
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &spoken));
    focus_ring(ui, &resp, pill, theme::ROW_RADIUS, p);
    let activity = sub.activity.trim();
    let now = line
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or(activity);
    let mut extras = Vec::new();
    if let Some(m) = sub.model.as_deref().filter(|m| !m.is_empty()) {
        extras.push(format!("Modelo: {m}"));
    }
    if sub.input_tokens + sub.output_tokens > 0 {
        extras.push(format!(
            "Tokens: {} in / {} out{}",
            int_br(sub.input_tokens),
            int_br(sub.output_tokens),
            if sub.cache_read_tokens > 0 {
                format!(" ({} cache)", int_br(sub.cache_read_tokens))
            } else {
                String::new()
            }
        ));
    }
    if let Some(wt) = &sub.worktree_path {
        extras.push(format!("Worktree: {wt}"));
    }
    let extra_str = if extras.is_empty() {
        String::new()
    } else {
        format!("\n{}", extras.join(" · "))
    };
    let tip = format!(
        "{}\n{status_lbl}{}{queue}{}\n{} · {}{extra_str}\nClique para acompanhar e controlar em tempo real",
        sub.role,
        if now.is_empty() || now == status_lbl {
            String::new()
        } else {
            format!(": {now}")
        },
        if !activity.is_empty() && activity != now && live {
            format!("\n{activity}")
        } else {
            String::new()
        },
        plural(sub.steps.len(), "passo", "passos"),
        fmt_secs(sub.elapsed_ms / 1000),
    );
    let open = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
        && act.is_none();
    SubRowOut { open, act }
}

/// O texto do chip dos subagentes: o que roda vem antes do que está em pausa; sem nenhum ativo,
/// quantos terminaram (e quantos deles falharam).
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
