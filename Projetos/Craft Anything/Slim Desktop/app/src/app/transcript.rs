use std::borrow::Cow;

use super::*;

#[derive(Clone, Debug)]
enum TranscriptAction {
    CopyUser,
    CopyReply,
    EditUser(String),
    Rewind { msg_idx: usize, text: String },
    ForkTurn { end_idx: usize },
    Retry(String),
    ToggleWork(usize),
    ReviewTurn(usize),
    OpenFile(String),
    OpenChanges,
    OpenProviders,
    CopyError,
    CopyStatus,
    JobOutput(String),
    JumpSession(u64),
}

/// Recua uma posição em bytes dentro de `text` até a fronteira de palavra mais próxima (em até 32
/// bytes), sem cortar palavras ao meio durante o streaming e sem afetar texto já completo.
pub(in crate::app) fn snap_streaming_boundary(text: &str, max_bytes: usize) -> usize {
    if max_bytes >= text.len() {
        return text.len();
    }
    if max_bytes == 0 {
        return 0;
    }
    let b = crate::text_util::floor_char_boundary(text, max_bytes);
    if b == 0 || b >= text.len() {
        return b;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let prev_word = text[..b].chars().next_back().is_some_and(is_word);
    let next_word = text[b..].chars().next().is_some_and(is_word);
    if !(prev_word && next_word) {
        return b;
    }
    let min_b = b.saturating_sub(32);
    for (idx, ch) in text[..b].char_indices().rev() {
        if idx < min_b {
            break;
        }
        if !is_word(ch) {
            let cut = idx + ch.len_utf8();
            if cut > 0 {
                return cut;
            }
            break;
        }
    }
    b
}

struct ReplyBarCtx<'a> {
    end_idx: usize,
    srow: egui::Rect,
    row_w: f32,
    enter: f32,
    reduce: bool,
    is_last: bool,
    waiting_held: bool,
    retry_prompt: Option<&'a str>,
    reply_text: &'a str,
    reply_at: Option<u64>,
    now: u64,
    offset: i64,
}

fn render_reply_actions_bar(
    ui: &mut Ui,
    p: &Palette,
    ctx: &ReplyBarCtx<'_>,
    actions: &mut Vec<TranscriptAction>,
) {
    let fit0 = ActionsFit::of(ctx.srow.width());
    let srow = if fit0 == ActionsFit::None {
        ui.allocate_exact_size(Vec2::new(ctx.row_w, REPLY_ACTIONS_H), Sense::hover())
            .0
    } else {
        ctx.srow
    };
    let fit = if fit0 == ActionsFit::None {
        ActionsFit::of(srow.width())
    } else {
        fit0
    };
    // Na última resposta as ações ficam sempre nítidas; nas anteriores ficam discretas até o hover.
    let base_t = if ctx.reduce {
        1.0
    } else {
        ctx.enter.clamp(0.0, 1.0)
    };
    if base_t <= 0.0 {
        return;
    }
    let reveal = if ctx.is_last {
        1.0
    } else {
        let near = ui.rect_contains_pointer(srow.expand2(Vec2::new(12.0, 18.0)));
        let h = anim(ui, Id::unique(("reply-bar-h", ctx.end_idx)), near);
        0.22 + 0.78 * h
    };
    let t = base_t * reveal;
    child_in(ui, srow, Layout::right_to_left(Align::Center), |bar| {
        if t < 1.0 {
            bar.multiply_opacity(t);
        }
        bar.spacing_mut().item_spacing.x = 2.0;
        let labeled = fit >= ActionsFit::Labeled;
        let action =
            |bar: &mut Ui, glyph: &str, name: &str, tip: &str| match (labeled, tip.is_empty()) {
                (false, _) => bar_icon(bar, glyph, name, p),
                (true, true) => icon_link(bar, glyph, name, p),
                (true, false) => icon_link(bar, glyph, name, p).on_hover_text(tip),
            };
        if !ctx.waiting_held
            && let Some(asked) = ctx.retry_prompt
            && action(
                bar,
                "↻",
                "Tentar de novo",
                "Manda a mesma mensagem outra vez",
            )
            .clicked()
        {
            actions.push(TranscriptAction::Retry(asked.to_owned()));
        }
        let fork_labeled = fit >= ActionsFit::Labeled && srow.width() >= 380.0;
        let fork_resp = if fork_labeled {
            icon_link(bar, "↗", "Continuar daqui", p)
        } else {
            bar_icon(bar, "↗", "Continuar daqui", p)
        };
        if fork_resp
            .on_hover_text("Abre uma nova conversa continuando a partir desta resposta")
            .clicked()
        {
            actions.push(TranscriptAction::ForkTurn {
                end_idx: ctx.end_idx,
            });
        }
        if action(bar, "⧉", "Copiar resposta", "").clicked() {
            bar.ctx().copy_text(ctx.reply_text.to_owned());
            actions.push(TranscriptAction::CopyReply);
        }
        if fit == ActionsFit::Timed
            && srow.width() >= 520.0
            && let Some(at) = ctx.reply_at
        {
            bar.add_space(theme::SPACE_S);
            bar.label(
                RichText::new(format!(
                    "Respondida {}",
                    when_label(at, ctx.now, ctx.offset)
                ))
                .size(theme::FS_CAPTION)
                .color(p.text3),
            );
        }
    });
}

fn render_continued_from(
    ui: &mut Ui,
    p: &Palette,
    origin: &store::ContinuedFrom,
    origin_exists: bool,
) -> bool {
    let mut jump = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let files_part = if origin.files > 0 {
            format!(" · {}", plural(origin.files, "arquivo", "arquivos"))
        } else {
            String::new()
        };
        let label = format!(
            "↳ Continuado de \"{}\"{files_part}",
            elide_chars(&origin.title, 44)
        );
        if origin_exists {
            if text_link(ui, &label, theme::FS_SMALL, p)
                .on_hover_text("Abrir a conversa original")
                .clicked()
            {
                jump = true;
            }
        } else {
            ui.label(RichText::new(label).size(theme::FS_SMALL).color(p.text3));
        }
    });
    ui.add_space(theme::SPACE_S);
    jump
}

fn off_screen_cached(ui: &Ui, top: f32, ch: f32) -> bool {
    let clip = ui.clip_rect().expand(160.0);
    top > clip.bottom() || top + ch < clip.top()
}

fn mark_search_hit(
    ui: &mut Ui,
    i: usize,
    r: egui::Rect,
    hits: &[usize],
    focus_hit: Option<usize>,
    scroll_hit: bool,
    p: &Palette,
) {
    if hits.binary_search(&i).is_err() {
        return;
    }
    // Achado da busca: um traço na margem esquerda da mensagem, sem moldura passando da coluna.
    let current = focus_hit == Some(i);
    let bar = egui::Rect::from_min_max(
        egui::pos2(r.left() - 12.0, r.top() + 2.0),
        egui::pos2(r.left() - 9.0, r.bottom() - 2.0),
    );
    rect_fill(
        ui.painter(),
        bar,
        theme::RADIUS_XXS,
        if current { p.ink } else { p.border_strong },
    );
    if current && scroll_hit {
        ui.scroll_to_rect(r, Some(Align::Center));
    }
}

fn render_mode_switch_divider(ui: &mut Ui, p: &Palette, mode_name: &str) {
    ui.add_space(theme::SPACE_S);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
    let caption = format!("Alternou para {mode_name}");
    let g = measure_text(
        ui.painter(),
        &caption,
        FontId::proportional(theme::FS_CAPTION),
    );
    let is_code = mode_name == Autonomy::Code.short();
    let pill_w = g.size().x + if is_code { 16.0 } else { 0.0 };
    let mid = r.center();
    let left_end = (mid.x - pill_w / 2.0 - 10.0).max(r.left());
    let right_start = (mid.x + pill_w / 2.0 + 10.0).min(r.right());
    if left_end > r.left() + 8.0 {
        ui.painter()
            .hline(r.left()..=left_end, mid.y, Stroke::new(1.0, p.border));
    }
    if right_start < r.right() - 8.0 {
        ui.painter()
            .hline(right_start..=r.right(), mid.y, Stroke::new(1.0, p.border));
    }
    let mut tx = mid.x - pill_w / 2.0;
    if is_code {
        paint_icon(
            ui.painter(),
            egui::pos2(tx + 6.0, mid.y),
            "code",
            11.0,
            p.text3,
        );
        tx += 16.0;
    }
    galley_mid_y(ui.painter(), tx, mid.y, g, p.text3);
    ui.add_space(theme::SPACE_XS);
}

#[allow(clippy::too_many_arguments)]
fn render_error_notice(
    ui: &mut Ui,
    p: &Palette,
    sid: u64,
    i: usize,
    text: &str,
    at_ms: u64,
    reps: usize,
    can_retry: bool,
    ago: Option<&str>,
    turn_user_text: Option<&str>,
    turn_model: Option<&str>,
    now: u64,
    offset: i64,
    rich_bg: bool,
    actions: &mut Vec<TranscriptAction>,
) {
    let (title, detail) = error_parts(text);
    let kind = error_kind(text);
    let right = match (reps, ago) {
        (0, a) => a.map(str::to_owned),
        (n, Some(a)) => Some(format!("{}× · {a}", n + 1)),
        (n, None) => Some(format!("{}×", n + 1)),
    };
    notice_card_styled(ui, p, Some(p.danger), rich_bg, |ui| {
        notice_head(ui, p, "alert", p.danger, &title, right.as_deref());
        notice_body(ui, |ui| {
            if matches!(kind, ErrorKind::SafetyFilter) {
                notice_detail(
                    ui,
                    p,
                    "Reescreva o pedido com contexto objetivo ou troque o modelo no seletor abaixo.",
                );
            }
            if !detail.is_empty() {
                notice_error_detail(ui, p, Id::unique(("erro-detalhe", sid, i)), &detail);
            }
            ui.add_space(theme::SPACE_S);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_M;
                // A saída que cada tipo de erro pede, antes de tentar de novo.
                let own_action = matches!(kind, ErrorKind::Login)
                    || (matches!(kind, ErrorKind::Context) && can_retry);
                let soft_icon = if p.dark { p.ink } else { p.page };
                match kind {
                    ErrorKind::Login
                        if Btn::new("Conectar provedor", Kind::Soft)
                            .small()
                            .icon("plug", soft_icon)
                            .show(ui, p)
                            .on_hover_text("Abre Configurações → Provedores")
                            .clicked() =>
                    {
                        actions.push(TranscriptAction::OpenProviders);
                    }
                    ErrorKind::Context
                        if can_retry
                            && Btn::new("Resumir a conversa", Kind::Soft)
                                .small()
                                .show(ui, p)
                                .on_hover_text("Roda /compact: resume o histórico para caber na janela do modelo")
                                .clicked() =>
                    {
                        actions.push(TranscriptAction::Retry(COMPACT_COMMAND.to_string()));
                    }
                    _ => {}
                }
                if can_retry {
                    let wait = match kind {
                        ErrorKind::Limit(secs) if at_ms > 0 => (at_ms + secs * 1000).saturating_sub(now),
                        _ => 0,
                    };
                    let label = if wait > 0 {
                        format!("Tentar de novo em {}", fmt_secs(wait.div_ceil(1000)))
                    } else {
                        "Tentar de novo".to_string()
                    };
                    if wait > 0 {
                        ui.ctx().request_repaint_after(Duration::from_millis(250));
                    }
                    let (kind_btn, icon_c) = if own_action {
                        (Kind::Secondary, p.text2)
                    } else if wait > 0 {
                        (Kind::Soft, p.text3)
                    } else {
                        (Kind::Soft, soft_icon)
                    };
                    if Btn::new(&label, kind_btn)
                        .small()
                        .icon("↻", icon_c)
                        .enabled(wait == 0)
                        .show(ui, p)
                        .on_hover_text("Manda a mesma mensagem outra vez")
                        .clicked()
                        && let Some(asked) = turn_user_text
                    {
                        actions.push(TranscriptAction::Retry(asked.to_owned()));
                    }
                }
                let mut copy_btn = |ui: &mut Ui| {
                    if icon_link(ui, "⧉", "Copiar detalhes", p)
                        .on_hover_text("Copia o erro com o modelo e a hora, para colar numa issue")
                        .clicked()
                    {
                        ui.ctx().copy_text(error_report(text, turn_model.unwrap_or(""), at_ms, now, offset));
                        actions.push(TranscriptAction::CopyError);
                    }
                };
                if ui.available_width() >= 140.0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), copy_btn);
                } else {
                    copy_btn(ui);
                }
            });
        });
    });
}

pub(in crate::app) fn is_turn_work_bridge(msgs: &[Msg], idx: usize) -> bool {
    let Some(Msg::Status {
        is_error: false,
        text,
        ..
    }) = msgs.get(idx)
    else {
        return false;
    };
    if job_notice(text).is_some()
        || mode_switch_label(text).is_some()
        || attachment_items(text).is_some()
    {
        return false;
    }
    msgs[idx + 1..]
        .iter()
        .take_while(|m| !matches!(m, Msg::User { .. } | Msg::Assistant { .. }))
        .any(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. }))
}

impl App {
    pub(in crate::app) fn transcript(&mut self, ui: &mut Ui, sid: u64) {
        let p = self.theme.palette;
        let cur_model = self.turn_model(sid);
        let Some((seen, len)) = self.store.session(sid).map(|s| (s.seen, s.messages.len())) else {
            return;
        };
        let mut jump_to_origin = None;
        if let Some(origin) = self
            .store
            .session(sid)
            .and_then(|s| s.continued_from.clone())
        {
            let exists = self.store.session(origin.session_id).is_some();
            if render_continued_from(ui, &p, &origin, exists) {
                if len == 0 {
                    self.select_session(origin.session_id);
                    return;
                }
                jump_to_origin = Some(origin.session_id);
            }
        }
        if len == 0 {
            ui.add_space(EMPTY_STATE_TOP);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Envie a primeira mensagem para o agente começar.")
                        .color(p.text3),
                );
            });
            return;
        }
        // Só altera `seen` quando chegou algo: mutar a cada quadro copiaria o Arc da conversa.
        if seen != len
            && let Some(s) = self.store.session_mut(sid)
        {
            s.seen = len;
        }
        let Some(sess) = self.store.session_arc(sid) else {
            return;
        };
        let msgs: &[Msg] = &sess.messages;
        let rich_bg = self
            .backdrop
            .is_rich_on(&self.store.settings.backdrop, true);
        let new_from = match self.new_from {
            Some((id, from)) if id == sid => from,
            _ => {
                let from = (seen > 0 && seen < msgs.len()).then_some(seen);
                self.new_from = Some((sid, from));
                from
            }
        }
        .filter(|&f| f < msgs.len() && !msgs[f..].iter().any(|m| matches!(m, Msg::User { .. })));
        let mut drew_new = false;
        let compact = self.store.settings.compact_chat;
        let den = theme::chat_density(compact);
        let spacing_before = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = den.item_spacing_y;
        let want_user_rects =
            ui.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowDown));
        let mut user_rects: Vec<egui::Rect> = Vec::new();
        self.drawn.messages = msgs.len();
        let running = self.busy(sid);
        let waiting_held = self.waiting_held.contains_key(&sid);
        let plan_visible = self.cached_plan_visible(sid, sess.rev, msgs);
        let reduce = self.store.settings.reduce_motion;
        let now = store::now_ms();
        let can_rewind = !running
            && !self.closing.contains_key(&sid)
            && self.store.session(sid).is_some_and(|s| {
                s.agent_session.is_some() && s.agent_session_kind == Some(AgentKind::Slim)
            });
        let mut actions: Vec<TranscriptAction> = jump_to_origin
            .into_iter()
            .map(TranscriptAction::JumpSession)
            .collect();
        let (mut turn_user, mut work_start, mut reply): (
            Option<usize>,
            Option<usize>,
            Option<usize>,
        ) = (None, None, None);
        let mut turn_had_status = false;
        let mut current_seg: Option<usize> = None;
        let mut last_work_start: Option<usize> = None;
        let offset = store::local_offset_s();
        let today = store::local_day(now, offset);

        let find_q = self
            .tcache
            .find
            .as_ref()
            .map(|f| f.query.trim().to_string())
            .filter(|q| !q.is_empty());
        let hits_rc = self.cached_find_hits(sid, sess.rev, msgs, running);
        let hits: &[usize] = hits_rc.as_deref().unwrap_or(&[]);
        let (focus_hit, scroll_hit) = match &mut self.tcache.find {
            Some(f) => {
                f.total = hits.len();
                f.current = f.current.min(hits.len().saturating_sub(1));
                (hits.get(f.current).copied(), f.scroll)
            }
            None => (None, false),
        };
        if let Some(q) = &find_q {
            set_temp(ui.ctx(), find_highlight_id(), q.clone());
        } else {
            ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
        }

        let collapse_lead_ins = self.store.settings.collapse_lead_ins;
        let mut layout = self.tcache.turn_layout.remove(&sid).unwrap_or_default();
        layout.sync_with_facts(
            msgs,
            sess.rev,
            TurnKey {
                ppp: ui.ctx().pixels_per_point().to_bits(),
                zoom: ui.ctx().zoom_factor().to_bits(),
                compact,
                collapse_lead_ins,
                today,
            },
            running,
            |idx, name, input| self.facts(sid, idx, name, input),
        );
        let (mut last_day, mut last_at, mut day_stale) = (None, None, false);
        let mut pending_lead_in: Option<String> = None;
        let turn_w = ui.available_width();
        let turn_left = ui.max_rect().left();
        let turn_gap = ui.spacing().item_spacing.y;
        let turn_clip = ui.clip_rect().expand(160.0);
        let mut next_seg = 0usize;
        let mut open_seg: Option<(usize, f32)> = None;
        let mut skipped_h = 0.0f32;
        let mut i = 0;

        while i < msgs.len() {
            if layout
                .segs
                .get(next_seg)
                .is_some_and(|s| s.start as usize == i)
            {
                if let Some((k, top)) = open_seg.take() {
                    layout.segs[k].measured(turn_w, ui.cursor().top() - top);
                }
                let k = next_seg;
                next_seg += 1;
                current_seg = Some(k);
                let end = i + layout.segs[k].len as usize;
                let focused = focus_hit.is_some_and(|f| (i..end).contains(&f));
                let old_turn = layout.segs[k].from_user && k + TURNS_OPEN < layout.segs.len();
                let fold_id = Id::unique(("turno-aberto", sid, i));
                let opened = old_turn && temp_flag(ui, fold_id);
                let folded = old_turn && !opened && !focused;
                layout.segs[k].set_folded(folded);
                let seg = layout.segs[k];
                let top = ui.cursor().top() + skipped_h;
                let off_screen = k + 1 < layout.segs.len() && !focused;
                if let Some(h) = seg.height(turn_w).filter(|h| {
                    off_screen && (top > turn_clip.bottom() || top + h < turn_clip.top())
                }) {
                    if seg.from_user {
                        if seg.user_at > 0 {
                            last_at = Some(seg.user_at);
                            day_stale = true;
                        }
                        (turn_user, work_start, reply) = (Some(i), None, None);
                        turn_had_status = false;
                    }
                    if want_user_rects && let Some(r) = seg.user {
                        user_rects.push(r.translate(Vec2::new(turn_left, top)));
                    }
                    skipped_h += h;
                    i = end;
                    continue;
                }
                if skipped_h > 0.0 {
                    ui.allocate_exact_size(
                        Vec2::new(turn_w, (skipped_h - turn_gap).max(0.0)),
                        Sense::hover(),
                    );
                    skipped_h = 0.0;
                }
                if std::mem::take(&mut day_stale) {
                    last_day = last_at.map(|at| store::local_day(at, offset));
                }
                open_seg = Some((k, ui.cursor().top()));
                if folded && let Msg::User { text, at_ms, .. } = &msgs[i] {
                    let meta = &layout.meta[k];
                    let row = folded_turn(
                        ui,
                        &p,
                        Id::unique(("turno-recolhido", sid, i)),
                        FoldedTurnInfo {
                            ask: text,
                            reply_preview: &meta.reply_preview,
                            steps: meta.step_count,
                            files: meta.file_count,
                            errors: meta.error_count,
                            at_ms: *at_ms,
                            now_ms: now,
                            offset_s: offset,
                            rich_bg,
                        },
                    );
                    if row.clicked() {
                        set_temp(ui.ctx(), fold_id, true);
                    }
                    user_rects.push(row.rect);
                    layout.segs[k].user =
                        Some(row.rect.translate(-Vec2::new(turn_left, row.rect.top())));
                    if *at_ms > 0 {
                        last_at = Some(*at_ms);
                        day_stale = true;
                    }
                    (turn_user, work_start, reply) = (Some(i), None, None);
                    turn_had_status = false;
                    i = end;
                    continue;
                }
                if opened {
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if text_link(ui, "Recolher o turno", theme::FS_CAPTION, &p).clicked() {
                            ui.data_mut(|d| d.remove_temp::<bool>(fold_id));
                        }
                    });
                }
            }
            if !drew_new && new_from.is_some_and(|f| starts_new(msgs, i, f)) {
                drew_new = true;
                ui.add_space(theme::SPACE_S);
                new_separator(ui, &p);
                ui.add_space(theme::SPACE_S);
            }
            match &msgs[i] {
                Msg::User { text, at_ms, model } => {
                    if !turn_had_status
                        && let Some(ri) = reply.take()
                        && let Msg::Assistant { text: answer } = &msgs[ri]
                    {
                        let srow = ui
                            .allocate_exact_size(Vec2::new(turn_w, REPLY_ACTIONS_H), Sense::hover())
                            .0;
                        let asked = turn_user.and_then(|u| match &msgs[u] {
                            Msg::User { text: t, .. } => Some(t.as_str()),
                            _ => None,
                        });
                        render_reply_actions_bar(
                            ui,
                            &p,
                            &ReplyBarCtx {
                                end_idx: i.saturating_sub(1),
                                srow,
                                row_w: turn_w,
                                enter: 1.0,
                                reduce,
                                is_last: false,
                                waiting_held: false,
                                retry_prompt: asked,
                                reply_text: answer,
                                reply_at: reply_time(msgs, ri),
                                now,
                                offset,
                            },
                            &mut actions,
                        );
                        ui.add_space(den.after_status);
                    }
                    if i == 0 {
                        ui.add_space(6.0);
                    } else {
                        let gap_top = (den.turn_gap * 0.45).max(4.0);
                        ui.add_space(gap_top);
                        let (div_r, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 1.0),
                            Sense::hover(),
                        );
                        let inset = (div_r.width() * 0.08).min(36.0);
                        ui.painter().hline(
                            (div_r.left() + inset)..=(div_r.right() - inset),
                            div_r.center().y,
                            Stroke::new(1.0, p.border.gamma_multiply(0.45)),
                        );
                        ui.add_space((den.turn_gap - gap_top - 1.0).max(4.0));
                    }
                    if *at_ms > 0 {
                        let day = store::local_day(*at_ms, offset);
                        if last_day != Some(day) && (last_day.is_some() || day != today) {
                            day_separator(ui, &store::day_label(*at_ms, now, offset), &p);
                        } else if turn_break(last_at, *at_ms) {
                            day_separator(ui, &store::clock(*at_ms, offset), &p);
                        }
                        last_day = Some(day);
                        last_at = Some(*at_ms);
                    }
                    if let Some(m) = model_switch(msgs, i) {
                        day_separator(ui, &format!("Trocou para {m}"), &p);
                    }
                    let now_t = ui.input(|inp| inp.time);
                    let bubble_t0_id = Id::unique(("bubble-t0", sid, i));
                    let enter = if reduce {
                        1.0
                    } else if let Some(t0) = ui.data(|d| d.get_temp::<f64>(bubble_t0_id)) {
                        anim_progress(ui.ctx(), t0, BUBBLE_ANIM_S as f64)
                    } else if store::now_ms().saturating_sub(*at_ms) < 500 {
                        set_temp(ui.ctx(), bubble_t0_id, now_t);
                        ui.ctx().request_repaint();
                        0.0
                    } else {
                        1.0
                    };
                    (turn_user, work_start, reply) = (Some(i), None, None);
                    turn_had_status = false;
                    let avail_w = ui.available_width();
                    let live =
                        running && !msgs[i + 1..].iter().any(|m| matches!(m, Msg::User { .. }));
                    let long_id = Id::unique(("msg-longa", sid, i));
                    let open_long = temp_flag(ui, long_id) || focus_hit == Some(i);
                    let ulen = text.len();
                    let usig = fast_msg_sig(text);
                    let uflags = HeightEntry::flags(
                        open_long,
                        !model.is_empty() && *model != cur_model,
                        compact,
                    );
                    if !live
                        && enter >= 1.0
                        && !open_long
                        && !(focus_hit == Some(i) && scroll_hit)
                        && let Some(ch) = self
                            .tcache
                            .user_heights
                            .get(&(sid, i))
                            .and_then(|e| e.get(ulen, usig, uflags, avail_w))
                        && off_screen_cached(ui, ui.cursor().top(), ch)
                    {
                        let r = ui
                            .allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover())
                            .0;
                        mark_search_hit(ui, i, r, hits, focus_hit, scroll_hit, &p);
                        user_rects.push(r);
                        if let Some((k, top)) = open_seg {
                            layout.segs[k].user = Some(r.translate(-Vec2::new(turn_left, top)));
                        }
                        i += 1;
                        continue;
                    }
                    let user_y0 = ui.cursor().top();
                    let dy = if reduce { 0.0 } else { (1.0 - enter) * 8.0 };
                    let show_bubble = |ui: &mut Ui| {
                        ui.multiply_opacity(enter);
                        let bubble_shadow = egui::epaint::Shadow {
                            offset: [0, 2],
                            blur: 7,
                            spread: 0,
                            color: Color32::from_black_alpha(if p.dark { 0x44 } else { 0x14 }),
                        };
                        let r = egui::Frame::new()
                            .fill(p.highlight)
                            .stroke(Stroke::new(1.0, p.border))
                            .shadow(bubble_shadow)
                            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                            .inner_margin(Margin::symmetric(16, if compact { 9 } else { 12 }))
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width() * 0.8);
                                let task = swarm::swarm_task(text).filter(|t| !t.is_empty());
                                let shown = match task {
                                    Some(task) => {
                                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                            let (r, resp) = ui.allocate_exact_size(
                                                Vec2::new(tag_width(ui.painter(), "swarm"), TAG_H),
                                                Sense::hover(),
                                            );
                                            ax_btn(&resp, "Modo swarm");
                                            paint_tag(
                                                ui.painter(),
                                                r.left_center(),
                                                "swarm",
                                                p.text2,
                                                p.border,
                                            );
                                        });
                                        task
                                    }
                                    None => text.as_str(),
                                };
                                let cut = user_preview(shown);
                                let fades = cut.is_some() && !open_long;
                                let fade_t = if cut.is_some() {
                                    ease_to(
                                        ui.ctx(),
                                        Id::unique(("msg-longa-fade", sid, i)),
                                        if fades { 1.0 } else { 0.0 },
                                        theme::MOTION_MOVE,
                                    )
                                } else {
                                    0.0
                                };
                                let body = match cut {
                                    Some(head) if !open_long => head.to_owned(),
                                    _ => shown.to_owned(),
                                };
                                let draw = |ui: &mut Ui| {
                                    let mut job = egui::text::LayoutJob::simple(
                                        body,
                                        FontId::proportional(theme::FS_READ),
                                        p.ink,
                                        ui.available_width(),
                                    );
                                    for s in &mut job.sections {
                                        s.format.line_height =
                                            Some(theme::FS_READ * den.line_height);
                                    }
                                    let galley = ui.painter().layout_job(job);
                                    let slot = ui.painter().add(egui::Shape::Noop);
                                    let resp =
                                        ui.add(egui::Label::new(galley.clone()).selectable(true));
                                    if let Some(q) = &find_q {
                                        let at = resp.rect.min.to_vec2();
                                        let shapes = find_match_rects(&galley, q)
                                            .into_iter()
                                            .map(|r| {
                                                egui::Shape::rect_filled(
                                                    r.translate(at),
                                                    CornerRadius::same(theme::RADIUS_XS),
                                                    search_mark(&p),
                                                )
                                            })
                                            .collect();
                                        ui.painter().set(slot, egui::Shape::Vec(shapes));
                                    }
                                    if fade_t > 0.01 {
                                        let h = (theme::FS_READ * den.line_height * 1.6)
                                            .min(resp.rect.height());
                                        let r = egui::Rect::from_min_max(
                                            egui::pos2(resp.rect.left(), resp.rect.bottom() - h),
                                            resp.rect.right_bottom(),
                                        );
                                        paint_fade(
                                            ui.painter(),
                                            r,
                                            p.highlight.gamma_multiply(fade_t),
                                            false,
                                        );
                                    }
                                };
                                if cut.is_some() {
                                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                        eased_height(ui, Id::unique(("msg-longa-h", sid, i)), draw);
                                        ui.add_space(theme::SPACE_XXS);
                                        let lbl = if open_long {
                                            "Mostrar menos".to_string()
                                        } else {
                                            format!(
                                                "Mostrar tudo ({})",
                                                plural(shown.lines().count(), "linha", "linhas")
                                            )
                                        };
                                        if text_link(ui, &lbl, theme::FS_SMALL, &p).clicked() {
                                            set_temp(ui.ctx(), long_id, !open_long);
                                        }
                                    });
                                } else {
                                    draw(ui);
                                }
                            })
                            .response
                            .rect;
                        if p.dark {
                            let inset = f32::from(theme::CARD_RADIUS);
                            ui.painter().line_segment(
                                [
                                    egui::pos2(r.left() + inset, r.top() + 1.0),
                                    egui::pos2(r.right() - inset, r.top() + 1.0),
                                ],
                                Stroke::new(
                                    1.0,
                                    Color32::from_white_alpha(0x12).gamma_multiply(enter),
                                ),
                            );
                        }
                        r
                    };
                    let bubble = if dy > 0.01 {
                        let top = ui.cursor().min;
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(egui::Rect::from_min_size(
                                    top + Vec2::new(0.0, dy),
                                    Vec2::new(avail_w, f32::INFINITY),
                                ))
                                .layout(Layout::right_to_left(Align::Min)),
                        );
                        let rect = show_bubble(&mut child);
                        let used = (child.min_rect().bottom() - (top.y + dy)).max(rect.height());
                        ui.allocate_exact_size(Vec2::new(avail_w, used), Sense::hover());
                        rect
                    } else {
                        ui.with_layout(Layout::right_to_left(Align::Min), show_bubble)
                            .inner
                    };
                    mark_search_hit(ui, i, bubble, hits, focus_hit, scroll_hit, &p);
                    user_rects.push(bubble);
                    if let Some((k, top)) = open_seg {
                        layout.segs[k].user = Some(bubble.translate(-Vec2::new(turn_left, top)));
                    }
                    if *at_ms > 0 {
                        let when = if store::local_day(*at_ms, offset) == today {
                            format!("Enviada às {}", store::clock(*at_ms, offset))
                        } else {
                            format!(
                                "Enviada em {}, {}",
                                store::day_label(*at_ms, now, offset),
                                store::clock(*at_ms, offset)
                            )
                        };
                        ui.interact(bubble, Id::unique(("hora-msg", sid, i)), Sense::hover())
                            .on_hover_text(when);
                    }
                    let show_model = !model.is_empty() && *model != cur_model;
                    let origin = ui.cursor().min;
                    let floats = bubble.left() - origin.x >= MSG_ACTIONS_W + theme::SPACE_M;
                    let shown = if !floats || show_model { 1.0 } else { 0.0 };
                    let row = egui::Rect::from_min_size(origin, Vec2::new(avail_w, MODEL_ROW_H));
                    let area = if floats {
                        let mid = bubble.center().y.max(bubble.bottom() - 23.0);
                        egui::Rect::from_min_max(
                            egui::pos2(origin.x, mid - MODEL_ROW_H / 2.0),
                            egui::pos2(bubble.left() - theme::SPACE_M, mid + MODEL_ROW_H / 2.0),
                        )
                    } else {
                        row.with_max_x(bubble.right())
                    };
                    let near = ui.rect_contains_pointer(bubble.union(area).expand(4.0));
                    let t = anim(ui, Id::unique(("acoes-msg", sid, i)), near);
                    if (floats || show_model) && shown > 0.0 && show_model {
                        let ink = p.text2.gamma_multiply(shown);
                        let mark_r = egui::Rect::from_center_size(
                            egui::pos2(row.left() + theme::TIMELINE_CHEVRON_X, row.center().y),
                            Vec2::splat(theme::TIMELINE_ICON_SIZE),
                        );
                        paint_agent_mark(ui.painter(), mark_r, AgentKind::Slim, ink);
                        if live && !reduce {
                            let turn = (ui.input(|inp| inp.time) * LOGO_SPIN_HZ).fract() as f32;
                            paint_logo_arc(
                                ui.painter(),
                                mark_r.center(),
                                mark_r.width() * 0.5,
                                turn,
                                p.ink,
                            );
                            ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
                        }
                        let taken = if floats {
                            0.0
                        } else {
                            MSG_ACTIONS_W + theme::SPACE_M
                        };
                        let max_w = (area.right() - row.left() - theme::TIMELINE_TEXT_X - taken)
                            .max(60.0)
                            .min(avail_w - theme::TIMELINE_TEXT_X);
                        let r = paint_elided(
                            ui.painter(),
                            egui::pos2(row.left() + theme::TIMELINE_TEXT_X, row.center().y),
                            &answer_label(model, &cur_model),
                            theme::medium(theme::FS_SMALL),
                            ink,
                            max_w,
                        );
                        let who = ui.interact(
                            mark_r.union(r),
                            Id::unique(("quem-respondeu", sid, i)),
                            Sense::hover(),
                        );
                        who.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Label,
                                true,
                                format!("Resposta do Slim com {model}"),
                            )
                        });
                        who.on_hover_text(format!("Respondida com {model}"));
                    }
                    if t > 0.0 {
                        child_in(ui, area, Layout::right_to_left(Align::Center), |bar| {
                            bar.multiply_opacity(t);
                            bar.spacing_mut().item_spacing.x = MSG_ACTIONS_GAP;
                            if bar_icon(bar, "✎", "Editar e reenviar", &p).clicked() {
                                actions.push(TranscriptAction::EditUser(text.clone()));
                            }
                            if can_rewind
                                && !is_non_turn_command_bubble(text)
                                && bar_icon(bar, "↩", "Voltar a este turno", &p).clicked()
                            {
                                actions.push(TranscriptAction::Rewind {
                                    msg_idx: i,
                                    text: text.clone(),
                                });
                            }
                            if bar_icon(bar, "⧉", "Copiar", &p).clicked() {
                                bar.ctx().copy_text(text.clone());
                                actions.push(TranscriptAction::CopyUser);
                            }
                        });
                    }
                    ui.add_space(egui::lerp(
                        theme::SPACE_M
                            ..=MODEL_ROW_H + ui.spacing().item_spacing.y + den.after_model,
                        shown,
                    ));
                    let long_settled =
                        eased_height_settled(ui.ctx(), Id::unique(("msg-longa-h", sid, i)));
                    if !near
                        && t == 0.0
                        && !live
                        && enter >= 1.0
                        && shown.fract() == 0.0
                        && long_settled
                    {
                        let total_h =
                            (ui.cursor().top() - user_y0 - ui.spacing().item_spacing.y).max(0.0);
                        HeightEntry::record(
                            &mut self.tcache.user_heights,
                            (sid, i),
                            ulen,
                            usig,
                            uflags,
                            avail_w,
                            total_h,
                        );
                    }
                    i += 1;
                }
                Msg::Assistant { text } => {
                    let streaming = running && i + 1 == msgs.len();
                    if collapse_lead_ins
                        && !streaming
                        && focus_hit != Some(i)
                        && msgs.get(i + 1).is_some_and(is_work_item)
                        && timeline_polish::is_lead_in(text)
                    {
                        let title = timeline_polish::lead_in_title(text);
                        if !title.is_empty() {
                            pending_lead_in = Some(title);
                            i += 1;
                            continue;
                        }
                    }
                    pending_lead_in = None;
                    let narration = is_narration(msgs, i);
                    let dim = anim(ui, Id::unique(("narracao", sid, i)), narration);
                    let pal = if dim > 0.0 {
                        Palette {
                            ink: p.ink.lerp_to_gamma(p.text2, dim),
                            ..p
                        }
                    } else {
                        p
                    };
                    let md =
                        MdStyle::of(&den, theme::FS_READ, den.line_height).with_rich_bg(rich_bg);
                    let id = Id::unique(("chegou", sid, i));
                    let prev = (!reduce)
                        .then(|| ui.data(|d| d.get_temp::<(f32, f64)>(id)))
                        .flatten();
                    if (streaming || prev.is_some())
                        && self.render_streaming_assistant(
                            ui, sid, i, text, streaming, prev, id, &pal, md, reduce,
                        )
                    {
                        i += 1;
                        continue;
                    }
                    if self
                        .tcache
                        .stream_md
                        .as_ref()
                        .is_some_and(|s| s.sid == sid && s.msg_idx == i)
                    {
                        self.tcache.stream_md = None;
                    }
                    let avail_w = ui.available_width();
                    let len = text.len();
                    let sig = fast_msg_sig(text);
                    let fold_id = Id::unique(("resposta-recolhida", sid, i));
                    let tops_id = Id::unique(("titulos-da-resposta", sid, i));
                    let folded_pref = focus_hit != Some(i) && temp_flag(ui, fold_id);
                    let mflags = HeightEntry::flags(folded_pref, compact, narration);
                    let r = if let Some(ch) = self
                        .tcache
                        .msg_heights
                        .get(&(sid, i))
                        .and_then(|e| e.get(len, sig, mflags, avail_w))
                        && !(focus_hit == Some(i) && scroll_hit)
                        && off_screen_cached(ui, ui.cursor().top(), ch)
                    {
                        ui.allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover())
                            .0
                    } else {
                        let scope_r = ui
                            .scope_builder(
                                egui::UiBuilder::new().id_salt(("msg-md", sid, i)),
                                |ui| {
                                    let parsed = (len > 1200 && !narration)
                                        .then(|| md_blocks_cached(&mut self.tcache.md, text));
                                    let blocks: &[MdBlock] = parsed.as_deref().unwrap_or(&[]);
                                    let long = parsed.is_some() && long_reply(text, blocks);
                                    let folded = long && folded_pref;
                                    let mut jump: Option<usize> = None;
                                    if long {
                                        let meta_heads = current_seg
                                            .and_then(|k| layout.meta.get(k))
                                            .filter(|m| {
                                                m.reply_idx == Some(i) && !m.headings.is_empty()
                                            })
                                            .map(|m| m.headings.as_slice());
                                        let block_heads: Vec<(u8, String)> = if meta_heads.is_some()
                                        {
                                            Vec::new()
                                        } else {
                                            blocks
                                                .iter()
                                                .filter_map(|b| match b {
                                                    MdBlock::Heading { level, text } => {
                                                        Some((*level, text.clone()))
                                                    }
                                                    _ => None,
                                                })
                                                .collect()
                                        };
                                        let heads: &[(u8, String)] =
                                            meta_heads.unwrap_or(&block_heads);
                                        let toc_id = Id::unique(("toc-aberto", sid, i));
                                        let toc_open = temp_flag(ui, toc_id);
                                        let surface = theme::adaptive_surface(
                                            &p,
                                            theme::SurfaceRole::Card,
                                            rich_bg,
                                            None,
                                        );
                                        card(
                                            ui,
                                            surface.fill,
                                            surface.stroke,
                                            theme::RADIUS_S,
                                            Margin::symmetric(10, 7),
                                            |ui| {
                                                ui.set_width(
                                                    (avail_w.min(theme::PROSE_MAX) - 20.0)
                                                        .max(120.0),
                                                );
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    if heads.len() >= 3 && !folded {
                                                        let toc_lbl = format!(
                                                            "{} Nesta resposta ({})",
                                                            if toc_open { "⌄" } else { "›" },
                                                            heads.len()
                                                        );
                                                        if text_link(
                                                            ui,
                                                            &toc_lbl,
                                                            theme::FS_CAPTION,
                                                            &p,
                                                        )
                                                        .on_hover_text(if toc_open {
                                                            "Ocultar índice"
                                                        } else {
                                                            "Mostrar tópicos desta resposta"
                                                        })
                                                        .clicked()
                                                        {
                                                            set_temp(ui.ctx(), toc_id, !toc_open);
                                                        }
                                                    }
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            let lbl = if folded {
                                                                "Mostrar a resposta inteira"
                                                            } else {
                                                                "Recolher"
                                                            };
                                                            if text_link(
                                                                ui,
                                                                lbl,
                                                                theme::FS_SMALL,
                                                                &p,
                                                            )
                                                            .clicked()
                                                            {
                                                                set_temp(
                                                                    ui.ctx(),
                                                                    fold_id,
                                                                    !folded,
                                                                );
                                                            }
                                                        },
                                                    );
                                                });
                                                if toc_open && heads.len() >= 3 && !folded {
                                                    ui.add_space(theme::SPACE_XS);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing =
                                                            Vec2::new(10.0, 4.0);
                                                        for (k, (lv, h)) in heads.iter().enumerate()
                                                        {
                                                            let prefix =
                                                                if *lv >= 3 { "↳ " } else { "" };
                                                            let item = format!(
                                                                "{prefix}{}",
                                                                elide_chars(h, 40)
                                                            );
                                                            if text_link(
                                                                ui,
                                                                &item,
                                                                theme::FS_SMALL,
                                                                &p,
                                                            )
                                                            .on_hover_text("Ir para esta parte")
                                                            .clicked()
                                                            {
                                                                jump = Some(k);
                                                            }
                                                        }
                                                    });
                                                }
                                            },
                                        );
                                        ui.add_space(theme::SPACE_M);
                                    }
                                    let md_top = ui.cursor().top();
                                    if let Some(k) = jump
                                        && let Some(off) = ui
                                            .data(|d| d.get_temp::<Vec<f32>>(tops_id))
                                            .and_then(|v| v.get(k).copied())
                                    {
                                        let at = egui::Rect::from_min_size(
                                            egui::pos2(ui.cursor().left(), md_top + off),
                                            Vec2::new(1.0, 28.0),
                                        );
                                        ui.scroll_to_rect(at.expand(8.0), Some(Align::TOP));
                                    }
                                    if folded {
                                        let cut = fold_cut(blocks);
                                        markdown_lite_blocks_styled(
                                            ui,
                                            &blocks[..cut],
                                            &pal,
                                            0,
                                            None,
                                            MdStyle {
                                                partial: true,
                                                ..md
                                            },
                                        );
                                        ui.horizontal(|ui| {
                                            if text_link(
                                                ui,
                                                &format!(
                                                    "Mostrar o resto ({})",
                                                    plural(blocks.len() - cut, "bloco", "blocos")
                                                ),
                                                theme::FS_SMALL,
                                                &p,
                                            )
                                            .clicked()
                                            {
                                                set_temp(ui.ctx(), fold_id, false);
                                            }
                                        });
                                    } else {
                                        if long {
                                            set_temp(
                                                ui.ctx(),
                                                heading_sink_id(),
                                                Vec::<f32>::new(),
                                            );
                                        }
                                        if let Some(blocks) = &parsed {
                                            markdown_lite_blocks_styled(
                                                ui, blocks, &pal, 0, None, md,
                                            );
                                        } else {
                                            markdown_lite_cached_styled(
                                                ui,
                                                text,
                                                &pal,
                                                &mut self.tcache.md,
                                                md,
                                            );
                                        }
                                        if long
                                            && let Some(tops) = ui.data_mut(|d| {
                                                d.remove_temp::<Vec<f32>>(heading_sink_id())
                                            })
                                            && !tops.is_empty()
                                        {
                                            let offs: Vec<f32> =
                                                tops.iter().map(|t| t - md_top).collect();
                                            set_temp(ui.ctx(), tops_id, offs);
                                        }
                                    }
                                },
                            )
                            .response
                            .rect;
                        HeightEntry::record(
                            &mut self.tcache.msg_heights,
                            (sid, i),
                            len,
                            sig,
                            mflags,
                            avail_w,
                            scope_r.height(),
                        );
                        scope_r
                    };
                    mark_search_hit(ui, i, r, hits, focus_hit, scroll_hit, &p);
                    reply = Some(i);
                    let next_is_status = matches!(
                        msgs.get(i + 1),
                        Some(Msg::Status {
                            is_error: false,
                            ..
                        })
                    );
                    ui.add_space(if narration {
                        den.after_narration
                    } else if next_is_status {
                        (den.before_changes - den.item_spacing_y).max(2.0)
                    } else {
                        4.0
                    });
                    i += 1;
                }
                Msg::Status {
                    text,
                    is_error,
                    at_ms,
                } => {
                    if !*is_error && let Some(mode_name) = mode_switch_label(text) {
                        render_mode_switch_divider(ui, &p, mode_name);
                        i += 1;
                        continue;
                    }
                    if !*is_error && let Some(items) = attachment_items(text) {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            ui.label(RichText::new("Anexos").size(theme::FS_SMALL).color(p.text3));
                            for (name, tip, shell) in &items {
                                attachment_chip(ui, &p, if *shell { ">_" } else { "📄" }, name)
                                    .on_hover_text(tip);
                            }
                        });
                        ui.add_space(theme::SPACE_XS);
                        i += 1;
                        continue;
                    }
                    if !*is_error && crate::slim::is_routine_context_prune_notice(text) {
                        i += 1;
                        continue;
                    }
                    if !*is_error && job_notice(text).is_some() {
                        let start = i;
                        let mut end = i + 1;
                        while end < msgs.len()
                            && (is_work_item(&msgs[end]) || is_turn_work_bridge(msgs, end))
                        {
                            end += 1;
                        }
                        if msgs[start..end]
                            .iter()
                            .any(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. }))
                        {
                            let active = running && end == msgs.len();
                            let turn_recovered = msgs[end..]
                                .iter()
                                .take_while(|m| !matches!(m, Msg::User { .. }))
                                .any(|m| {
                                    matches!(
                                        m,
                                        Msg::Assistant { .. }
                                            | Msg::Status {
                                                is_error: false,
                                                ..
                                            }
                                    )
                                });
                            work_start = Some(start);
                            last_work_start = Some(start);
                            let lead = pending_lead_in.take();
                            let mut picked_job = None;
                            self.work_group(
                                ui,
                                sid,
                                start,
                                &msgs[start..end],
                                active,
                                turn_recovered,
                                plan_visible,
                                den,
                                now,
                                None,
                                lead,
                                &mut picked_job,
                            );
                            if let Some(j) = picked_job {
                                actions.push(TranscriptAction::JobOutput(j));
                            }
                            i = end;
                            continue;
                        }
                        let surface =
                            theme::adaptive_surface(&p, theme::SurfaceRole::Card, rich_bg, None);
                        card(
                            ui,
                            surface.fill,
                            surface.stroke,
                            theme::BLOCK_RADIUS,
                            Margin::symmetric(8, 4),
                            |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for msg in &msgs[start..end] {
                                    if let Msg::Status { text, at_ms, .. } = msg
                                        && let Some(job) = job_notice(text)
                                    {
                                        let j_age = if *at_ms > 0 {
                                            now.saturating_sub(*at_ms) as f32 / 1000.0
                                        } else {
                                            f32::MAX
                                        };
                                        let j_enter = if reduce || j_age >= BUBBLE_ANIM_S {
                                            1.0
                                        } else {
                                            egui::emath::easing::cubic_out(j_age / BUBBLE_ANIM_S)
                                        };
                                        if paint_bg_job_row(
                                            ui,
                                            &p,
                                            &job,
                                            true,
                                            den.tool_row_h,
                                            j_enter,
                                        )
                                        .clicked()
                                        {
                                            actions.push(TranscriptAction::JobOutput(
                                                job.id.to_string(),
                                            ));
                                        }
                                    }
                                }
                            },
                        );
                        ui.add_space(
                            (den.after_work_closed - ui.spacing().item_spacing.y).max(2.0),
                        );
                        i = end;
                        continue;
                    }
                    let c = if *is_error { p.danger } else { p.text3 };
                    let reps = if *is_error {
                        msgs[i + 1..]
                            .iter()
                            .take_while(|m| matches!(m, Msg::Status { text: t, is_error: true, .. } if t == text))
                            .count()
                    } else {
                        0
                    };
                    let last_of_turn = msgs[i + 1 + reps..]
                        .iter()
                        .take_while(|m| !matches!(m, Msg::User { .. }))
                        .all(|m| matches!(m, Msg::Status { text, is_error: false, .. } if is_aside(text)));
                    let ago =
                        (*at_ms > 0).then(|| match store::relative_time(*at_ms, now).as_str() {
                            "agora" => "agora".to_string(),
                            t => format!("há {t}"),
                        });
                    let age = if *at_ms > 0 {
                        now.saturating_sub(*at_ms) as f32 / 1000.0
                    } else {
                        f32::MAX
                    };
                    let enter = if reduce || age >= BUBBLE_ANIM_S {
                        1.0
                    } else {
                        egui::emath::easing::cubic_out(age / BUBBLE_ANIM_S)
                    };
                    if enter < 1.0 {
                        ui.ctx().request_repaint();
                    }
                    turn_had_status = true;
                    let cached_files = current_seg
                        .and_then(|k| layout.meta.get(k))
                        .filter(|m| m.status_idx == Some(i) || last_of_turn)
                        .map(|m| Cow::Borrowed(m.files.as_slice()));
                    let files: Cow<'_, [TurnFile]> = match cached_files {
                        Some(f) => f,
                        None => {
                            let mut built = Vec::new();
                            if let Some(u) = turn_user {
                                for (k, m) in msgs.iter().enumerate().take(i).skip(u + 1) {
                                    if let Msg::Tool {
                                        name,
                                        input,
                                        is_error: false,
                                        ..
                                    } = m
                                    {
                                        let f = self.facts(sid, k, name, input);
                                        add_turn_files(&mut built, &f.files, f.stats);
                                    }
                                }
                            }
                            Cow::Owned(built)
                        }
                    };
                    let row_w = ui.available_width();
                    let shown = done_label(text, work_start.is_some());
                    let tip = match (&ago, work_start.is_some()) {
                        (Some(a), true) => format!("Mostra os passos. Terminou {a}."),
                        (None, true) => "Mostra os passos.".to_string(),
                        (Some(a), false) => format!("Terminou {a}"),
                        (None, false) => String::new(),
                    };
                    let in_card = !files.is_empty() && hosts_changes_card(msgs, i, running);
                    let merged = !*is_error && !in_card && work_start.is_some() && shown == DONE;
                    let near = ui.clip_rect().expand(400.0).contains(ui.cursor().min);
                    let marks = if in_card && near {
                        self.turn_file_marks(ui.ctx(), sid, files.as_ref())
                    } else {
                        Vec::new()
                    };
                    let mut show_turn_card =
                        |ui: &mut Ui,
                         lead: Option<CardLead<'_>>,
                         actions: &mut Vec<TranscriptAction>| {
                            let out = ui.scope(|ui| {
                                ui.multiply_opacity(enter);
                                changes_card(
                                    ui,
                                    &p,
                                    CardSpec {
                                        id: Id::unique(("mudancas-do-turno", sid, i)),
                                        files: files.as_ref(),
                                        marks: &marks,
                                        lead,
                                        rich_bg,
                                    },
                                    |ui| self.turn_review_foot(ui, sid, i),
                                )
                            });
                            match out.inner {
                                Some(CardPick::File(f)) => {
                                    actions.push(TranscriptAction::OpenFile(f))
                                }
                                Some(CardPick::All) => actions.push(TranscriptAction::OpenChanges),
                                Some(CardPick::Lead) => {
                                    if let Some(ws) = work_start {
                                        actions.push(TranscriptAction::ToggleWork(ws));
                                    }
                                }
                                Some(CardPick::Review) => {
                                    actions.push(TranscriptAction::ReviewTurn(i))
                                }
                                None => {}
                            }
                        };
                    if *is_error {
                        if i > 0 {
                            ui.add_space(theme::SPACE_XS);
                        }
                        let can_retry =
                            last_of_turn && !running && !waiting_held && turn_user.is_some();
                        let (turn_user_text, turn_model) = match turn_user.map(|u| &msgs[u]) {
                            Some(Msg::User {
                                text: t, model: m, ..
                            }) => (Some(t.as_str()), Some(m.as_str())),
                            _ => (None, None),
                        };
                        let dy = if !reduce && enter < 1.0 {
                            (1.0 - enter) * 4.0
                        } else {
                            0.0
                        };
                        ui.scope(|ui| {
                            if dy > 0.05 {
                                ui.add_space(dy);
                            }
                            ui.multiply_opacity(enter);
                            render_error_notice(
                                ui,
                                &p,
                                sid,
                                i,
                                text,
                                *at_ms,
                                reps,
                                can_retry,
                                ago.as_deref(),
                                turn_user_text,
                                turn_model,
                                now,
                                offset,
                                rich_bg,
                                &mut actions,
                            );
                        });
                        if in_card {
                            show_turn_card(ui, None, &mut actions);
                        }
                    } else {
                        let srow = if in_card {
                            show_turn_card(
                                ui,
                                Some(CardLead {
                                    text: &shown,
                                    color: c,
                                    tip: &tip,
                                    toggles: work_start.is_some(),
                                }),
                                &mut actions,
                            );
                            if last_of_turn && !running && reply.is_some() {
                                ui.add_space(theme::SPACE_XS);
                                Some(
                                    ui.allocate_exact_size(
                                        Vec2::new(row_w, REPLY_ACTIONS_H),
                                        Sense::hover(),
                                    )
                                    .0,
                                )
                            } else {
                                None
                            }
                        } else if merged {
                            let size = Vec2::new(row_w, REPLY_ACTIONS_H);
                            let fits_in_gap = matches!(msgs.get(i + 1), Some(Msg::User { .. }))
                                && den.turn_gap >= REPLY_ACTIONS_H + theme::SPACE_S;
                            Some(if fits_in_gap {
                                egui::Rect::from_min_size(ui.cursor().min, size)
                            } else {
                                ui.allocate_exact_size(size, Sense::hover()).0
                            })
                        } else if shown.contains('\n') {
                            let (head, body) = shown
                                .split_once('\n')
                                .map(|(h, b)| (h.trim(), b.trim()))
                                .unwrap_or((shown.as_str(), ""));
                            ui.scope(|ui| {
                                ui.multiply_opacity(enter);
                                notice_card_styled(ui, &p, None, rich_bg, |ui| {
                                    notice_head(ui, &p, "ⓘ", p.text2, head, ago.as_deref());
                                    notice_body(ui, |ui| {
                                        if !body.is_empty() {
                                            let g = prose(ui, body, p.text2, ui.available_width());
                                            ui.add(egui::Label::new(g).selectable(true));
                                        }
                                        ui.add_space(theme::SPACE_XS);
                                        if icon_link(ui, "⧉", "Copiar", &p)
                                            .on_hover_text("Copia o texto deste aviso")
                                            .clicked()
                                        {
                                            ui.ctx().copy_text(shown.clone());
                                            actions.push(TranscriptAction::CopyStatus);
                                        }
                                    });
                                });
                            });
                            None
                        } else {
                            let row = ui.scope(|ui| {
                                ui.multiply_opacity(enter);
                                ui.horizontal(|ui| {
                                    ui.set_min_height(20.0);
                                    let sense = if work_start.is_some() {
                                        Sense::click()
                                    } else {
                                        Sense::hover()
                                    };
                                    let label = ui.add(
                                        egui::Label::new(
                                            RichText::new(&shown).size(theme::FS_SMALL).color(c),
                                        )
                                        .wrap()
                                        .sense(sense),
                                    );
                                    if let Some(ws) = work_start {
                                        if label.hovered() {
                                            let r = label.rect;
                                            ui.painter().hline(
                                                r.x_range(),
                                                r.bottom() - 1.0,
                                                Stroke::new(1.0, c),
                                            );
                                        }
                                        if hand(label).on_hover_text(&tip).clicked() {
                                            actions.push(TranscriptAction::ToggleWork(ws));
                                        }
                                    } else if !tip.is_empty() {
                                        label.on_hover_text(&tip);
                                    }
                                });
                            });
                            let r = row.response.rect;
                            let right = r.left() + row_w;
                            Some(egui::Rect::from_min_max(
                                egui::pos2((r.right() + ACTIONS_GAP).min(right), r.top()),
                                egui::pos2(right, r.bottom()),
                            ))
                        };
                        if let (true, false, Some(ri), Some(srow)) =
                            (last_of_turn, running, reply, srow)
                            && let Msg::Assistant { text: answer } = &msgs[ri]
                        {
                            let asked = turn_user.and_then(|u| match &msgs[u] {
                                Msg::User { text: t, .. } => Some(t.as_str()),
                                _ => None,
                            });
                            render_reply_actions_bar(
                                ui,
                                &p,
                                &ReplyBarCtx {
                                    end_idx: i + reps,
                                    srow,
                                    row_w,
                                    enter,
                                    reduce,
                                    is_last: i + 1 + reps >= msgs.len(),
                                    waiting_held,
                                    retry_prompt: asked,
                                    reply_text: answer,
                                    reply_at: reply_time(msgs, ri),
                                    now,
                                    offset,
                                },
                                &mut actions,
                            );
                        }
                    }
                    ui.add_space(if *is_error || in_card {
                        den.after_card
                    } else {
                        den.after_status
                    });
                    i += 1 + reps;
                }
                Msg::Tool { .. } | Msg::Thinking { .. } => {
                    let start = i;
                    while i < msgs.len() && (is_work_item(&msgs[i]) || is_turn_work_bridge(msgs, i))
                    {
                        i += 1;
                    }
                    let active = running && i == msgs.len();
                    let turn_recovered = msgs[i..]
                        .iter()
                        .take_while(|m| !matches!(m, Msg::User { .. }))
                        .any(|m| {
                            matches!(
                                m,
                                Msg::Assistant { .. }
                                    | Msg::Status {
                                        is_error: false,
                                        ..
                                    }
                            )
                        });
                    work_start = Some(start);
                    last_work_start = Some(start);
                    let lead = pending_lead_in.take();
                    let mut picked_job = None;
                    self.work_group(
                        ui,
                        sid,
                        start,
                        &msgs[start..i],
                        active,
                        turn_recovered,
                        plan_visible,
                        den,
                        now,
                        None,
                        lead,
                        &mut picked_job,
                    );
                    if let Some(j) = picked_job {
                        actions.push(TranscriptAction::JobOutput(j));
                    }
                }
            }
        }
        if let Some((k, top)) = open_seg.take() {
            layout.segs[k].measured(turn_w, ui.cursor().top() - top);
        }
        if !running
            && !turn_had_status
            && let Some(ri) = reply.take()
            && let Msg::Assistant { text: answer } = &msgs[ri]
        {
            let srow = ui
                .allocate_exact_size(Vec2::new(turn_w, REPLY_ACTIONS_H), Sense::hover())
                .0;
            let asked = turn_user.and_then(|u| match &msgs[u] {
                Msg::User { text: t, .. } => Some(t.as_str()),
                _ => None,
            });
            render_reply_actions_bar(
                ui,
                &p,
                &ReplyBarCtx {
                    end_idx: msgs.len().saturating_sub(1),
                    srow,
                    row_w: turn_w,
                    enter: 1.0,
                    reduce,
                    is_last: true,
                    waiting_held,
                    retry_prompt: asked,
                    reply_text: answer,
                    reply_at: reply_time(msgs, ri),
                    now,
                    offset,
                },
                &mut actions,
            );
            ui.add_space(den.after_status);
        }
        let post_assistant_phase = running
            && matches!(msgs.last(), Some(Msg::Assistant { .. }))
            && live_post_assistant_phase(self.activity.get(&sid)).is_some();
        if (running
            && !matches!(
                msgs.last(),
                Some(Msg::Tool { .. } | Msg::Thinking { .. } | Msg::Assistant { .. })
            ))
            || post_assistant_phase
        {
            let since = if post_assistant_phase {
                None
            } else {
                turn_user.and_then(|u| match &msgs[u] {
                    Msg::User { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                    _ => None,
                })
            };
            let mut picked_job = None;
            self.work_group(
                ui,
                sid,
                msgs.len(),
                &[],
                true,
                false,
                plan_visible,
                den,
                now,
                since,
                None,
                &mut picked_job,
            );
            if let Some(j) = picked_job {
                actions.push(TranscriptAction::JobOutput(j));
            }
        }

        let focus = ui.memory(|m| m.focused());
        if focus.is_none() || (focus == Some(composer_id()) && self.composer.trim().is_empty()) {
            let (up, down, toggle_steps) = ui.input_mut(|inp| {
                (
                    inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp),
                    inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown),
                    inp.consume_key(egui::Modifiers::ALT, egui::Key::E),
                )
            });
            let top = ui.clip_rect().top() + 8.0;
            let to = if up {
                user_rects.iter().rev().find(|r| r.top() < top - 4.0)
            } else if down {
                user_rects.iter().find(|r| r.top() > top + 4.0)
            } else {
                None
            };
            if let Some(r) = to {
                ui.scroll_to_rect(r.expand(8.0), Some(Align::TOP));
            }
            if toggle_steps && let Some(start) = last_work_start {
                actions.push(TranscriptAction::ToggleWork(start));
            }
        }
        ui.spacing_mut().item_spacing = spacing_before;
        if self.tcache.turn_layout.len() >= TURN_LAYOUTS_MAX {
            self.tcache.turn_layout.clear();
        }
        self.tcache.turn_layout.insert(sid, layout);
        drop(sess);

        let mut open_changes = false;
        let mut open_file: Option<String> = None;
        for act in actions {
            match act {
                TranscriptAction::JumpSession(target_sid) => self.select_session(target_sid),
                TranscriptAction::CopyUser => {
                    self.toast_with("Mensagem copiada.", ToastIcon::Ok, None);
                }
                TranscriptAction::CopyReply => {
                    self.toast_with("Resposta copiada.", ToastIcon::Ok, None);
                }
                TranscriptAction::ToggleWork(start) => {
                    let id = ui.make_persistent_id(("work", sid, start));
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            id,
                            false,
                        );
                    state.toggle(ui);
                    state.store(ui.ctx());
                    self.user_toggled_work.insert((sid, start));
                }
                TranscriptAction::Retry(text) => {
                    if self.send_inner(sid, text) {
                        self.queue_held.remove(&sid);
                    }
                }
                TranscriptAction::ReviewTurn(msg_idx) => {
                    self.request_turn_review(sid, msg_idx);
                }
                TranscriptAction::OpenFile(f) => open_file = Some(f),
                TranscriptAction::OpenChanges => open_changes = true,
                TranscriptAction::EditUser(text) => {
                    let had_draft =
                        !self.composer.trim().is_empty() && self.composer.trim() != text.trim();
                    let prev = std::mem::replace(&mut self.composer, text);
                    focus_composer_at_end(ui.ctx(), &self.composer);
                    if had_draft {
                        self.toast_with(
                            "Rascunho anterior substituído.",
                            ToastIcon::Info,
                            Some(("Desfazer", ToastAction::RestoreComposer(prev))),
                        );
                    }
                }
                TranscriptAction::Rewind { msg_idx, text } => {
                    self.request_rewind_dialog(sid, msg_idx, text);
                }
                TranscriptAction::ForkTurn { end_idx } => {
                    self.fork_session_at_turn(sid, end_idx);
                }
                TranscriptAction::OpenProviders => self.open_providers(),
                TranscriptAction::CopyError => {
                    self.toast_with("Detalhes do erro copiados.", ToastIcon::Ok, None);
                }
                TranscriptAction::CopyStatus => {
                    self.toast_with("Copiado.", ToastIcon::Ok, None);
                }
                TranscriptAction::JobOutput(job) => {
                    let engine = self
                        .store
                        .session(sid)
                        .and_then(|s| Some((s.agent_session.clone()?, self.run_cwd(s)?)));
                    if !engine.is_some_and(|(id, cwd)| crate::slim::job_output(&cwd, &id, &job)) {
                        self.toast(
                            "O Slim desta conversa já fechou: a saída do job não está mais disponível.",
                        );
                    }
                }
            }
        }
        if let Some(f) = open_file {
            self.show_file_diff(ui.ctx(), sid, &f);
        } else if open_changes {
            let pid = self.store.session(sid).map(|s| s.project_id);
            self.open_ws_tab(pid, WsTab::Changes);
        }
        if let Some(cmd) = ui.data_mut(|d| d.remove_temp::<String>(terminal_request_id())) {
            self.take_to_terminal(cmd);
        }
        if let Some(file) = ui.data_mut(|d| d.remove_temp::<String>(file_request_id())) {
            self.open_project_file(ui.ctx(), sid, &file);
        }
        if let Some(text) = ui.data_mut(|d| d.remove_temp::<String>(fix_request_id()))
            && self.send_inner(sid, text)
        {
            self.queue_held.remove(&sid);
        }
        ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
    }

    fn cached_plan_visible(&mut self, sid: u64, rev: u64, msgs: &[Msg]) -> bool {
        if !self.runs.contains_key(&sid) {
            return false;
        }
        if let Some(&(cached_rev, visible)) = self.plan_visible_cache.get(&sid)
            && cached_rev == rev
        {
            return visible;
        }
        let visible = msgs
            .iter()
            .rev()
            .take_while(|m| !matches!(m, Msg::User { .. }))
            .find_map(|m| match m {
                Msg::Tool { name, input, .. } => todo_items(name, input),
                _ => None,
            })
            .is_some_and(|items| items.iter().any(|(_, st)| *st != TodoState::Done));
        self.plan_visible_cache.insert(sid, (rev, visible));
        visible
    }

    fn cached_find_hits(
        &mut self,
        sid: u64,
        rev: u64,
        msgs: &[Msg],
        running: bool,
    ) -> Option<std::rc::Rc<[usize]>> {
        let f = self.tcache.find.as_ref()?;
        let throttled = running
            && self
                .tcache
                .find_hits_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(250));
        Some(match &self.tcache.find_hits {
            Some((id, crev, len, q, h))
                if *id == sid
                    && *q == f.query
                    && ((*crev == rev && *len == msgs.len()) || throttled) =>
            {
                h.clone()
            }
            _ => {
                let h: std::rc::Rc<[usize]> = find_hits(msgs, &f.query).into();
                self.tcache.find_hits = Some((sid, rev, msgs.len(), f.query.clone(), h.clone()));
                self.tcache.find_hits_at = Some(Instant::now());
                h
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_streaming_assistant(
        &mut self,
        ui: &mut Ui,
        sid: u64,
        i: usize,
        text: &str,
        streaming: bool,
        prev: Option<(f32, f64)>,
        id: Id,
        pal: &Palette,
        md: MdStyle,
        reduce: bool,
    ) -> bool {
        let now_t = ui.input(|inp| inp.time);
        let reset_stream = self
            .tcache
            .stream_md
            .as_ref()
            .is_none_or(|s| s.sid != sid || s.msg_idx != i || text.len() < s.counted_bytes);
        let state = match &mut self.tcache.stream_md {
            Some(s) if !reset_stream => s,
            slot => slot.insert(StreamMdState {
                sid,
                msg_idx: i,
                counted_bytes: 0,
                counted_chars: 0,
                stable_bytes: 0,
                stable_blocks: Vec::new(),
                last_shown_chars: 0,
                last_shown_bytes: 0,
            }),
        };
        if state.counted_bytes < text.len() && text.is_char_boundary(state.counted_bytes) {
            state.counted_chars += text[state.counted_bytes..].chars().count();
            state.counted_bytes = text.len();
        } else if state.counted_bytes != text.len() {
            state.counted_chars = text.chars().count();
            state.counted_bytes = text.len();
        }
        let total = state.counted_chars;
        let mut shown_n = total;
        if !reduce && (streaming || prev.is_some_and(|(n, _)| (n as usize) < total)) {
            let next = match prev {
                Some((n, last)) => reveal_step(n, total, (now_t - last) as f32),
                None => initial_reveal_step(total),
            };
            set_temp(ui.ctx(), id, (next, now_t));
            shown_n = next as usize;
            if shown_n < total {
                let focused = ui.input(|i| i.focused);
                ui.ctx()
                    .request_repaint_after(Duration::from_millis(if focused { 16 } else { 100 }));
            }
        }
        let revealing = !reduce && shown_n < total;
        if !streaming && !revealing {
            if prev.is_some() {
                ui.data_mut(|d| d.remove::<(f32, f64)>(id));
            }
            return false;
        }
        let since = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id.with("desde"), || now_t));
        let t = if reduce {
            1.0
        } else {
            anim_progress(ui.ctx(), since, PAGE_ANIM_S)
        };
        let grew = id.with("cresceu");
        let (len, at) = ui
            .data(|d| d.get_temp::<(usize, f64)>(grew))
            .unwrap_or((0, now_t));
        if len != total {
            set_temp(ui.ctx(), grew, (total, now_t));
        }
        let flowing = revealing || len != total || now_t - at < CARET_HOLD_S;
        let caret_alpha = if reduce {
            0.75
        } else if flowing {
            0.90
        } else {
            let phase = ((now_t - at) * CARET_BLINK_HZ * std::f64::consts::TAU).cos() as f32;
            0.30 + 0.60 * (0.5 + 0.5 * phase)
        };
        let raw_bytes = if shown_n >= total {
            text.len()
        } else if shown_n >= state.last_shown_chars
            && state.last_shown_bytes <= text.len()
            && text.is_char_boundary(state.last_shown_bytes)
        {
            let b = text[state.last_shown_bytes..]
                .char_indices()
                .nth(shown_n - state.last_shown_chars)
                .map_or(text.len(), |(o, _)| state.last_shown_bytes + o);
            state.last_shown_chars = shown_n;
            state.last_shown_bytes = b;
            b
        } else {
            let b = text
                .char_indices()
                .nth(shown_n)
                .map_or(text.len(), |(o, _)| o);
            state.last_shown_chars = shown_n;
            state.last_shown_bytes = b;
            b
        };
        let shown_bytes = if shown_n >= total {
            text.len()
        } else {
            snap_streaming_boundary(text, raw_bytes)
        };
        if state.stable_bytes > shown_bytes || !text.is_char_boundary(state.stable_bytes) {
            state.stable_bytes = 0;
            state.stable_blocks.clear();
        }
        let tail_sanitized = sanitize_streaming_tail(&text[state.stable_bytes..shown_bytes]);
        let split = find_stable_md_split(tail_sanitized);
        if split > 0 {
            state
                .stable_blocks
                .extend(md_blocks(&tail_sanitized[..split]));
            state.stable_bytes += split;
        }
        let tail_blocks = md_blocks(&tail_sanitized[split..]);
        let caret_ok = streaming
            && live_post_assistant_phase(self.activity.get(&sid)).is_none()
            && !matches!(
                tail_blocks.last(),
                Some(MdBlock::Table { .. } | MdBlock::Rule)
            );
        if caret_ok {
            set_temp::<Option<egui::Rect>>(ui.ctx(), caret_sink_id(), None);
        }
        let fallback_pos = ui.cursor().min;
        ui.scope_builder(egui::UiBuilder::new().id_salt(("msg-md", sid, i)), |ui| {
            ui.multiply_opacity(stream_fade_opacity(t));
            if !state.stable_blocks.is_empty() {
                markdown_lite_blocks_styled(
                    ui,
                    &state.stable_blocks,
                    pal,
                    0,
                    tail_blocks.first(),
                    MdStyle {
                        partial: true,
                        ..md
                    },
                );
            }
            if !tail_blocks.is_empty() {
                markdown_lite_blocks_styled(
                    ui,
                    &tail_blocks,
                    pal,
                    state.stable_blocks.len(),
                    None,
                    MdStyle {
                        streaming: true,
                        ..md
                    },
                );
            }
        });
        if caret_ok {
            let caret_pos = ui
                .data_mut(|d| d.remove_temp::<Option<egui::Rect>>(caret_sink_id()))
                .flatten();
            let caret_h = theme::FS_READ * 1.05;
            let caret_rect = match caret_pos {
                Some(r) => egui::Rect::from_min_size(
                    egui::pos2(r.right() + 2.0, r.center().y - caret_h / 2.0),
                    Vec2::new(2.0, caret_h),
                ),
                None => egui::Rect::from_min_size(
                    egui::pos2(fallback_pos.x, fallback_pos.y + 2.0),
                    Vec2::new(2.0, caret_h),
                ),
            };
            rect_fill(
                ui.painter(),
                caret_rect,
                theme::RADIUS_XXS,
                pal.ink.gamma_multiply(caret_alpha * t),
            );
        }
        if !reduce && ui.input(|i| i.focused) {
            // Avoid 30 Hz full-window repaints solely to pulse a paused 2px caret.
            let wait = if flowing { CARET_HOLD_S } else { 0.125 };
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(wait));
        }
        ui.add_space(theme::SPACE_XS);
        true
    }

    fn request_rewind_dialog(&mut self, sid: u64, msg_idx: usize, text: String) {
        if is_non_turn_command_bubble(&text) {
            self.toast("Comandos locais não criam turno para rewind.");
            return;
        }
        let Some((cwd, agent_sid)) = self
            .store
            .session(sid)
            .and_then(|s| Some((self.run_cwd(s)?, s.agent_session.clone()?)))
        else {
            return;
        };
        let turns = crate::slim::session_turns(&cwd, &agent_sid);
        let user_ord = self
            .store
            .session(sid)
            .map(|s| {
                s.messages[..msg_idx]
                    .iter()
                    .filter(|m| is_turn_user_msg(m))
                    .count()
            })
            .unwrap_or(0);
        let needle = text.lines().next().unwrap_or("").trim();
        let picked = turns
            .get(user_ord)
            .filter(|t| t.prompt == needle || text.trim_start().starts_with(&t.prompt))
            .or_else(|| {
                turns.iter().rfind(|t| {
                    (!needle.is_empty() && t.prompt == needle)
                        || text.trim_start().starts_with(&t.prompt)
                })
            })
            .or_else(|| turns.get(user_ord));
        let Some(turn) = picked else {
            self.toast("Turno ainda não está salvo ou não finalizado no histórico do Slim.");
            return;
        };
        let has_checkpoint = turn.checkpoint.is_some();
        let preview = turn
            .checkpoint
            .as_ref()
            .and_then(|cp| crate::slim::preview_turn_restore(&cwd, cp).ok())
            .map(|sum| (sum.restored_files.len(), sum.removed_files.len()));
        self.dlg.dialog = Some(Dialog::RewindTurn {
            sid,
            msg_idx,
            first_seq: turn.first_seq,
            prompt: text,
            has_checkpoint,
            restore_files: has_checkpoint,
            preview,
            error: String::new(),
        });
    }

    pub(in crate::app) fn fork_session_at_turn(&mut self, sid: u64, end_idx: usize) {
        let Some(src) = self.store.session(sid).cloned() else {
            return;
        };
        if src.messages.is_empty() {
            return;
        }
        let end = end_idx.min(src.messages.len() - 1);
        let kept_msgs = src.messages[..=end].to_vec();
        let mut files: Vec<TurnFile> = Vec::new();
        for (idx, msg) in kept_msgs.iter().enumerate() {
            if let Msg::Tool {
                name,
                input,
                is_error: false,
                ..
            } = msg
            {
                let f = self.facts(sid, idx, name, input);
                add_turn_files(&mut files, &f.files, f.stats);
            }
        }
        let forked_context = self
            .session_context_pair(Some(sid), src.project_id)
            .unwrap_or((0, 0));
        let has_later_user = src.messages[end + 1..].iter().any(is_turn_user_msg);
        let forked_journal = if src.agent_session_kind == Some(AgentKind::Slim)
            && let Some(agent_sid) = src.agent_session.as_ref()
            && let Some(cwd) = self.run_cwd(&src)
            && let Some(src_path) = crate::slim::session_path(&cwd, agent_sid)
        {
            let next_user_ord = kept_msgs.iter().filter(|m| is_turn_user_msg(m)).count();
            let next_turn_seq = has_later_user
                .then(|| {
                    crate::slim::session_turns(&cwd, agent_sid)
                        .get(next_user_ord)
                        .map(|t| t.index)
                })
                .flatten();
            let stamp = store::now_ms();
            let mut forked_id = None;
            for attempt in 0..16u32 {
                let candidate = if attempt == 0 {
                    format!("fork-{stamp}")
                } else {
                    format!("fork-{stamp}-{attempt}")
                };
                let res = match next_turn_seq {
                    Some(seq) => {
                        slim_core::session::fork_session_before_turn(&src_path, seq, &candidate)
                    }
                    None if !has_later_user => {
                        slim_core::session::fork_session_completed(&src_path, &candidate)
                    }
                    None => break,
                };
                match res {
                    Ok(_) => {
                        forked_id = Some(candidate);
                        break;
                    }
                    Err(slim_core::session::TurnError::Io(err))
                        if err.kind() == std::io::ErrorKind::AlreadyExists =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
            forked_id
        } else {
            None
        };
        let origin = store::ContinuedFrom {
            session_id: sid,
            title: src.title.clone(),
            files: files.len(),
        };
        let new_sid = self.store.add_session(src.project_id);
        let base_title = if src.title.is_empty() {
            "Conversa".to_string()
        } else {
            elide_chars(&src.title, 42)
        };
        if let Some(ns) = self.store.session_mut(new_sid) {
            ns.title = format!("{base_title} (ramificação)");
            ns.spend_msg_offset = kept_msgs.len();
            ns.messages = kept_msgs;
            ns.seen = ns.messages.len();
            ns.unread = false;
            ns.model_override = src.model_override;
            ns.autonomy_override = src.autonomy_override;
            ns.cwd = src.cwd;
            ns.continued_from = Some(origin);
            if !has_later_user && forked_context.1 > 0 {
                ns.context = forked_context;
            } else if forked_context.1 > 0 {
                ns.context = (0, forked_context.1);
            }
            if let Some(aid) = forked_journal {
                ns.agent_session = Some(aid);
                ns.agent_session_kind = Some(AgentKind::Slim);
            }
        }
        self.select_session(new_sid);
        self.comp.focus = true;
        self.mark_dirty();
        self.toast_with(
            "Nova conversa ramificada a partir daqui.",
            ToastIcon::Ok,
            None,
        );
    }

    pub(in crate::app) fn switch_ws_project(&mut self, pid: u64) {
        if self.ws.project == Some(pid) {
            return;
        }
        let cur_tab = self.ws.tab;
        let next = self.ws_saved.remove(&pid).unwrap_or_else(|| WsState {
            project: Some(pid),
            tab: cur_tab,
            ..Default::default()
        });
        let mut prev = std::mem::replace(&mut self.ws, next);
        if let Some(old_pid) = prev.project {
            prev.changes.discard_confirm = None;
            // Release the heavy ProjectIndexDaemon Arc + FSEvents watcher while
            // stashed (keeps lightweight `prev.index.files` for suffix lookup).
            prev.index.daemon = None;
            prev.index.wake = None;
            if self.ws_saved.len() >= 4
                && !self.ws_saved.contains_key(&old_pid)
                && let Some(&evict_pid) = self.ws_saved.keys().next()
            {
                self.ws_saved.remove(&evict_pid);
            }
            self.ws_saved.insert(old_pid, prev);
        }
        self.ws.project = Some(pid);
    }

    /// Abre uma aba do painel do projeto trocando antes para o `WsState` do projeto indicado.
    pub(in crate::app) fn open_ws_tab(&mut self, pid: Option<u64>, tab: WsTab) {
        if let Some(pid) = pid {
            self.switch_ws_project(pid);
        }
        self.swarm.ui.open = false;
        self.store.settings.show_workspace = true;
        self.ws.tab = Some(tab);
        match tab {
            WsTab::Changes => self.ws.changes.at = None,
            WsTab::Terminal => self.ws.focus_term = true,
            WsTab::Files | WsTab::Context | WsTab::Subagents => {}
        }
        self.mark_dirty();
    }

    pub(in crate::app) fn ensure_terminal_session(&mut self, pid: u64, dir: &Path) {
        if !self.term.sessions.get(&pid).is_none_or(Vec::is_empty) {
            return;
        }
        match crate::terminal::TerminalSession::spawn(dir, 24, 80) {
            Ok(session) => {
                self.term.sessions.entry(pid).or_default().push(session);
                self.term.active.insert(pid, 0);
                self.term.errors.remove(&pid);
            }
            Err(err) => {
                self.term.errors.insert(pid, err);
            }
        }
    }

    /// Abre no painel do projeto (aba Arquivos) um arquivo citado na conversa.
    pub(in crate::app) fn open_project_file(&mut self, ctx: &egui::Context, sid: u64, rel: &str) {
        let Some((pid, root)) = self
            .store
            .session(sid)
            .and_then(|s| Some((s.project_id, self.run_cwd(s)?)))
        else {
            return;
        };
        let expanded: PathBuf = if let Some(rest) = rel.strip_prefix("~/")
            && let Some(home) = crate::util::home_dir()
        {
            home.join(rest)
        } else {
            PathBuf::from(rel)
        };
        let full = if expanded.is_absolute() {
            if !expanded.is_file() {
                self.toast(format!("Não achei o arquivo {rel}."));
                return;
            }
            expanded
        } else {
            let clean = rel.trim_start_matches("./");
            let root_canon = root.canonicalize().ok();
            let direct = root.join(clean);
            let is_inside = |p: &Path| {
                p.canonicalize()
                    .ok()
                    .zip(root_canon.as_ref())
                    .is_some_and(|(f, r)| f.starts_with(r))
            };
            if direct.is_file() && is_inside(&direct) {
                direct
            } else {
                let suffix = format!("/{clean}");
                let ws_state = if self.ws.project == Some(pid) {
                    Some(&self.ws)
                } else {
                    self.ws_saved.get(&pid)
                };
                let Some(found) = ws_state
                    .filter(|w| w.dir.as_deref().is_none_or(|d| d == root.as_path()))
                    .and_then(|w| w.tree.all_files.as_ref())
                    .and_then(|list| {
                        list.iter()
                            .find(|p| *p == clean || p.ends_with(&suffix))
                            .map(|p| root.join(p))
                    })
                    .filter(|p| p.is_file() && is_inside(p))
                else {
                    self.toast(format!("Não achei {rel} na pasta do projeto."));
                    return;
                };
                found
            }
        };
        self.open_ws_tab(Some(pid), WsTab::Files);
        if let Some(proj) = self.store.project(pid).cloned() {
            let ws_dir = self.active_workspace_dir(&proj);
            self.sync_ws_dir(ctx, &ws_dir);
        }
        self.open_preview(ctx, &full);
    }

    /// Põe o comando no campo do terminal do painel do projeto, com o foco nele.
    pub(in crate::app) fn take_to_terminal(&mut self, cmd: String) {
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        self.open_ws_tab(Some(pid), WsTab::Terminal);
        if let Some(dir) = self
            .store
            .project(pid)
            .map(|p| self.active_workspace_dir(p))
        {
            self.ensure_terminal_cwd(pid, &dir);
            self.ensure_terminal_session(pid, &dir);
        }
        let idx = *self.term.active.get(&pid).unwrap_or(&0);
        if let Some(tabs) = self.term.sessions.get_mut(&pid) {
            let target = if idx < tabs.len() { idx } else { 0 };
            if let Some(session) = tabs.get_mut(target) {
                session.queue_text(cmd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_rect(shape: &egui::Shape, needle: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| text_rect(s, needle)),
            egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        }
    }

    #[test]
    fn msg_md_code_id_is_stable_when_earlier_message_is_skipped() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let msg0 = (0..45)
            .map(|n| format!("P{n}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let code_lines = (0..35)
            .map(|n| format!("let v{n} = {n};"))
            .collect::<Vec<_>>()
            .join("\n");
        let msg1 = format!("```rust\n{code_lines}\n```");
        {
            let s = st.session_mut(sid).unwrap();
            s.messages.push(Msg::Assistant { text: msg0 });
            s.messages.push(Msg::Assistant { text: msg1 });
        }
        let mut app = App::new(st, None, None);
        let ctx = crate::app::tests::headless();

        let big_screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1360.0, 4000.0));
        let run_transcript = |app: &mut App, t: f64, events: Vec<egui::Event>, clip: egui::Rect| {
            let mut raw = crate::app::tests::input(t, events);
            raw.screen_rect = Some(big_screen);
            let mut out = ctx.run_ui(raw, |ui| {
                ui.set_clip_rect(clip);
                app.transcript(ui, sid);
            });
            out.textures_delta.clear();
            out
        };

        // Frame 1: both messages rendered; find expand link on message 1's code block.
        let out1 = run_transcript(&mut app, 0.0, Vec::new(), big_screen);
        let expand_rect = out1
            .shapes
            .iter()
            .find_map(|s| text_rect(&s.shape, "Mostrar todas as 35 linhas"))
            .expect("expand button on message 1 must render on frame 1");
        let msg0_h = app
            .tcache
            .msg_heights
            .get(&(sid, 0))
            .expect("msg 0 height cached")
            .sizes
            .get(1360.0, 2000.0)
            .expect("msg 0 height recorded");

        // Click expand on message 1 -> sets `code_id.with("expandido")` = true.
        let click = vec![
            egui::Event::PointerMoved(expand_rect.center()),
            egui::Event::PointerButton {
                pos: expand_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: expand_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let _out1b = run_transcript(&mut app, 0.05, click, big_screen);
        let out1c = run_transcript(&mut app, 0.08, Vec::new(), big_screen);
        assert!(
            out1c
                .shapes
                .iter()
                .any(|s| text_rect(&s.shape, "Recolher").is_some()),
            "message 1 code block must expand after click"
        );

        // Frame 2: clip above msg0_h + 200 so msg 0 is skipped via `off_screen_cached`,
        // while msg 1 remains inside `clip.expand(160.0)` and renders.
        let skip_clip =
            egui::Rect::from_min_max(egui::pos2(0.0, msg0_h + 220.0), egui::pos2(1360.0, 4000.0));
        let out2 = run_transcript(&mut app, 0.10, Vec::new(), skip_clip);
        assert!(
            out2.shapes
                .iter()
                .any(|s| text_rect(&s.shape, "Recolher").is_some()),
            "message 1 code_id must stay identical when message 0 is skipped"
        );
        assert!(
            !out2
                .shapes
                .iter()
                .any(|s| text_rect(&s.shape, "Mostrar todas as 35 linhas").is_some()),
            "message 1 must not lose its expanded state when message 0 is skipped"
        );
    }

    #[test]
    fn cached_find_hits_throttles_while_running_and_flushes_on_idle_or_query_change() {
        let mut st = Store::default();
        let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.tcache.find = Some(Find {
            query: "alvo".into(),
            current: 0,
            total: 0,
            focus: false,
            scroll: false,
        });

        let mut msgs = vec![Msg::Assistant {
            text: "primeiro alvo".into(),
        }];
        let h1 = app.cached_find_hits(sid, 1, &msgs, true).unwrap();
        assert_eq!(&*h1, &[0]);

        // While running within 250ms, new message is throttled and cached Rc is reused.
        msgs.push(Msg::Assistant {
            text: "segundo alvo".into(),
        });
        let h2 = app.cached_find_hits(sid, 2, &msgs, true).unwrap();
        assert!(std::rc::Rc::ptr_eq(&h1, &h2));
        assert_eq!(&*h2, &[0]);

        // When query changes, recomputation is immediate even while running.
        app.tcache.find.as_mut().unwrap().query = "segundo".into();
        let h3 = app.cached_find_hits(sid, 2, &msgs, true).unwrap();
        assert_eq!(&*h3, &[1]);

        // When running transitions to false, recomputation is immediate on rev change.
        app.tcache.find.as_mut().unwrap().query = "alvo".into();
        let _ = app.cached_find_hits(sid, 2, &msgs, true).unwrap();
        msgs.push(Msg::Assistant {
            text: "terceiro alvo".into(),
        });
        let h4 = app.cached_find_hits(sid, 3, &msgs, false).unwrap();
        assert_eq!(&*h4, &[0, 1, 2]);
    }
}
