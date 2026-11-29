use super::*;

impl App {
    pub(in crate::app) fn transcript(&mut self, ui: &mut Ui, sid: u64) {
        let p = self.theme.palette;
        // O modelo de agora: o rótulo de cada resposta só repete o nome quando ele foi outro.
        let cur_model = self.turn_model(sid);
        let Some((seen, len)) = self.store.session(sid).map(|s| (s.seen, s.messages.len())) else {
            return;
        };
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
        // O que a pessoa já tinha visto desta conversa; daqui em diante, ela vê tudo. Só altera a
        // sessão quando chegou algo: alterar a cada quadro copiava a conversa inteira sempre que
        // um salvamento ainda segurava o retrato dela (`Arc::make_mut`).
        if seen != len
            && let Some(s) = self.store.session_mut(sid)
        {
            s.seen = len;
        }
        // Lê as mensagens da própria sessão compartilhada durante o desenho, sem copiar nem tirar
        // nada dela. Solto antes de qualquer alteração da sessão, no fim.
        let Some(sess) = self.store.session_arc(sid) else {
            return;
        };
        let msgs: &[Msg] = &sess.messages;
        // Ao abrir a conversa: "Novas mensagens" onde a pessoa tinha parado (some quando ela responde).
        let new_from = match self.new_from {
            Some((id, from)) if id == sid => from,
            _ => {
                let from = (seen > 0 && seen < msgs.len()).then_some(seen);
                self.new_from = Some((sid, from));
                from
            }
        };
        let new_from = new_from.filter(|&f| {
            f < msgs.len() && !msgs[f..].iter().any(|m| matches!(m, Msg::User { .. }))
        });
        let mut drew_new = false;
        // Conversa compacta ou confortável: mesma régua de densidade do painel Swarm.
        let compact = self.store.settings.compact_chat;
        let den = theme::chat_density(compact);
        let spacing_before = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = den.item_spacing_y;
        // Onde está cada pedido da pessoa: só o ⌥↑ / ⌥↓ usa, então só é montado com a seta apertada.
        let want_user_rects =
            ui.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowDown));
        let mut user_rects: Vec<egui::Rect> = Vec::new();
        self.drawn.messages = msgs.len();
        let running = self.busy(sid);
        let plan_visible = if self.runs.contains_key(&sid) {
            if let Some(&(cached_rev, visible)) = self.plan_visible_cache.get(&sid)
                && cached_rev == sess.rev
            {
                visible
            } else {
                let visible = msgs
                    .iter()
                    .rev()
                    .take_while(|m| !matches!(m, Msg::User { .. }))
                    .find_map(|m| match m {
                        Msg::Tool { name, input, .. } => todo_items(name, input),
                        _ => None,
                    })
                    .is_some_and(|items| items.iter().any(|(_, st)| *st != TodoState::Done));
                self.plan_visible_cache.insert(sid, (sess.rev, visible));
                visible
            }
        } else {
            false
        };
        let reduce = self.store.settings.reduce_motion;
        let now = store::now_ms();
        let mut edit = None;
        let mut rewind_req: Option<(usize, String)> = None;
        let can_rewind = !running
            && !self.closing.contains_key(&sid)
            && self.store.session(sid).is_some_and(|s| {
                s.agent_session.is_some() && s.agent_session_kind == Some(AgentKind::Slim)
            });
        let mut copied = false;
        // O turno atual: a mensagem da pessoa, o último bloco de passos e a última resposta.
        let mut turn_user: Option<usize> = None;
        let mut work_start: Option<usize> = None;
        let mut reply: Option<(usize, egui::Rect)> = None;
        let mut toggle_work: Option<usize> = None;
        let mut retry: Option<String> = None;
        let mut reply_copied = false;
        let mut open_changes = false;
        let mut review_turn: Option<usize> = None;
        let mut job_out: Option<String> = None;
        let mut open_providers = false;
        let mut error_copied = false;
        let offset = store::local_offset_s();
        let today = store::local_day(now, offset);
        // Busca na conversa: as mensagens que têm o texto, e a que está em foco.
        let find_q = self
            .tcache
            .find
            .as_ref()
            .map(|f| f.query.trim().to_string())
            .filter(|q| !q.is_empty());
        // Com a conversa e o texto iguais aos do quadro anterior, os achados são os mesmos.
        let hits_rc: Option<std::rc::Rc<[usize]>> = match &self.tcache.find {
            Some(f) => Some(match &self.tcache.find_hits {
                Some((id, rev, len, q, h))
                    if *id == sid && *rev == sess.rev && *len == msgs.len() && *q == f.query =>
                {
                    h.clone()
                }
                _ => {
                    let h: std::rc::Rc<[usize]> = find_hits(msgs, &f.query).into();
                    self.tcache.find_hits =
                        Some((sid, sess.rev, msgs.len(), f.query.clone(), h.clone()));
                    h
                }
            }),
            None => None,
        };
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
            ui.data_mut(|d| d.insert_temp(find_highlight_id(), q.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
        }
        let mut jump_to_session: Option<u64> = None;
        if let Some(origin) = self
            .store
            .session(sid)
            .and_then(|s| s.continued_from.clone())
        {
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
                let exists = self.store.session(origin.session_id).is_some();
                if exists {
                    if text_link(ui, &label, theme::FS_SMALL, &p)
                        .on_hover_text("Abrir a conversa original")
                        .clicked()
                    {
                        jump_to_session = Some(origin.session_id);
                    }
                } else {
                    ui.label(RichText::new(label).size(theme::FS_SMALL).color(p.text3));
                }
            });
            ui.add_space(theme::SPACE_S);
        }
        let mark = |ui: &mut Ui, i: usize, r: egui::Rect| {
            if hits.binary_search(&i).is_ok() {
                // Achado da busca: um traço na margem esquerda da mensagem (em tinta no que está em
                // foco, apagado nos outros), sem moldura passando da coluna.
                let current = focus_hit == Some(i);
                let bar = egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top() + 2.0),
                    egui::pos2(r.left() - 9.0, r.bottom() - 2.0),
                );
                ui.painter().rect_filled(
                    bar,
                    CornerRadius::same(theme::RADIUS_XXS),
                    if current { p.ink } else { p.border_strong },
                );
                if current && scroll_hit {
                    ui.scroll_to_rect(r, Some(Align::Center));
                }
            }
        };
        let mut last_day: Option<i64> = None;
        let mut last_at: Option<u64> = None;
        let mut open_file: Option<String> = None;
        // Turnos inteiros fora da tela viram um espaço só, com a altura estável já medida: o
        // quadro passa pelos turnos perto da tela, não pela conversa toda. O último turno (onde o
        // agente trabalha) e o do achado em foco na busca são sempre desenhados.
        let collapse_lead_ins = self.store.settings.collapse_lead_ins;
        let mut layout = self.tcache.turn_layout.remove(&sid).unwrap_or_default();
        layout.sync(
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
        );
        let mut pending_lead_in: Option<String> = None;
        let turn_w = ui.available_width();
        let turn_left = ui.max_rect().left();
        let turn_gap = ui.spacing().item_spacing.y;
        let turn_clip = ui.clip_rect().expand(160.0);
        let mut next_seg = 0usize;
        let mut open_seg: Option<(usize, f32)> = None;
        let mut skipped_h = 0.0f32;
        let mut day_stale = false;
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
                let end = i + layout.segs[k].len as usize;
                let focused = focus_hit.is_some_and(|f| (i..end).contains(&f));
                // Turno antigo recolhe sozinho para uma linha, a não ser aberto à mão ou com o
                // achado da busca dentro dele.
                let old_turn = layout.segs[k].from_user && k + TURNS_OPEN < layout.segs.len();
                let fold_id = Id::unique(("turno-aberto", sid, i));
                let opened = old_turn && ui.data(|d| d.get_temp::<bool>(fold_id)).unwrap_or(false);
                let folded = old_turn && !opened && !focused;
                layout.segs[k].set_folded(folded);
                let seg = layout.segs[k];
                let top = ui.cursor().top() + skipped_h;
                let off_screen = k + 1 < layout.segs.len() && !focused;
                if let Some(h) = seg.height(turn_w).filter(|h| {
                    off_screen && (top > turn_clip.bottom() || top + h < turn_clip.top())
                }) {
                    // O que o desenho do turno deixaria para os seguintes (o dia sai de `last_at`
                    // quando o próximo turno desenhado abrir).
                    if seg.from_user {
                        if seg.user_at > 0 {
                            last_at = Some(seg.user_at);
                            day_stale = true;
                        }
                        turn_user = Some(i);
                        work_start = None;
                        reply = None;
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
                    let (steps, files) = *layout.segs[k]
                        .fold_meta
                        .get_or_insert_with(|| turn_fold_meta(&msgs[i..end]));
                    let row = folded_turn(
                        ui,
                        &p,
                        Id::unique(("turno-recolhido", sid, i)),
                        text,
                        steps,
                        files,
                    );
                    if row.clicked() {
                        ui.data_mut(|d| d.insert_temp(fold_id, true));
                    }
                    user_rects.push(row.rect);
                    layout.segs[k].user =
                        Some(row.rect.translate(-Vec2::new(turn_left, row.rect.top())));
                    // O que o desenho do turno deixaria para os seguintes, como no turno pulado.
                    if *at_ms > 0 {
                        last_at = Some(*at_ms);
                        day_stale = true;
                    }
                    turn_user = Some(i);
                    work_start = None;
                    reply = None;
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
                    // Cada turno novo ganha mais respiro: separa da resposta (e do status) anterior.
                    ui.add_space(if i == 0 { 6.0 } else { den.turn_gap });
                    // Turno de outro dia: o dia no meio da conversa ("Ontem", "12 de nov.").
                    if *at_ms > 0 {
                        let day = store::local_day(*at_ms, offset);
                        if last_day != Some(day) && (last_day.is_some() || day != today) {
                            day_separator(ui, &store::day_label(*at_ms, now, offset), &p);
                        } else if turn_break(last_at, *at_ms) {
                            // Pausa longa no mesmo dia: a hora em que a conversa voltou.
                            day_separator(ui, &store::clock(*at_ms, offset), &p);
                        }
                        last_day = Some(day);
                        last_at = Some(*at_ms);
                    }
                    // O modelo mudou desde o pedido anterior: uma marca entre os turnos.
                    if let Some(m) = model_switch(msgs, i) {
                        day_separator(ui, &format!("Trocou para {m}"), &p);
                    }
                    // A mensagem que acabou de ser enviada entra subindo e clareando.
                    let age = store::now_ms().saturating_sub(*at_ms) as f32 / 1000.0;
                    let enter = if reduce || age >= BUBBLE_ANIM_S {
                        1.0
                    } else {
                        egui::emath::easing::cubic_out(age / BUBBLE_ANIM_S)
                    };
                    if enter < 1.0 {
                        ui.ctx().request_repaint();
                    }
                    turn_user = Some(i);
                    work_start = None;
                    reply = None;
                    let avail_w = ui.available_width();
                    let live =
                        running && !msgs[i + 1..].iter().any(|m| matches!(m, Msg::User { .. }));
                    let long_id = Id::unique(("msg-longa", sid, i));
                    let open_long = ui.data(|d| d.get_temp::<bool>(long_id)).unwrap_or(false)
                        || focus_hit == Some(i);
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
                        && {
                            let top = ui.cursor().top();
                            let clip = ui.clip_rect().expand(160.0);
                            top > clip.bottom() || top + ch < clip.top()
                        }
                    {
                        let r = ui
                            .allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover())
                            .0;
                        mark(ui, i, r);
                        user_rects.push(r);
                        if let Some((k, top)) = open_seg {
                            layout.segs[k].user = Some(r.translate(-Vec2::new(turn_left, top)));
                        }
                        i += 1;
                        continue;
                    }
                    let user_y0 = ui.cursor().top();
                    let bubble = ui
                        .with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.multiply_opacity(enter);
                            egui::Frame::new()
                                .outer_margin(Margin {
                                    top: if reduce {
                                        0
                                    } else {
                                        ((1.0 - enter) * 8.0) as i8
                                    },
                                    bottom: 0,
                                    left: 0,
                                    right: 0,
                                })
                                .fill(p.highlight)
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(16, if compact { 9 } else { 12 }))
                                .show(ui, |ui| {
                                    ui.set_max_width(ui.available_width() * 0.8);
                                    // A mensagem que começou o swarm: a etiqueta no lugar do comando.
                                    let task = swarm::swarm_task(text).filter(|t| !t.is_empty());
                                    let shown = match task {
                                        Some(task) => {
                                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                                let (r, resp) = ui.allocate_exact_size(
                                                    Vec2::new(
                                                        tag_width(ui.painter(), "swarm"),
                                                        TAG_H,
                                                    ),
                                                    Sense::hover(),
                                                );
                                                resp.widget_info(|| {
                                                    egui::WidgetInfo::labeled(
                                                        egui::Role::Label,
                                                        true,
                                                        "Modo swarm",
                                                    )
                                                });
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
                                    // Mensagem longa: o começo e "Mostrar tudo" embaixo (abre sozinha num achado da busca).
                                    let cut = user_preview(shown);
                                    // Recolhida, o texto vai sumindo embaixo, até o "Mostrar tudo".
                                    let fades = cut.is_some() && !open_long;
                                    let body = match cut {
                                        Some(head) if !open_long => head.to_owned(),
                                        _ => shown.to_owned(),
                                    };
                                    let draw = |ui: &mut Ui| {
                                        // O balão encosta à direita, mas as linhas dele começam à esquerda.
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
                                        let resp = ui
                                            .add(egui::Label::new(galley.clone()).selectable(true));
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
                                        if fades {
                                            let h = (theme::FS_READ * den.line_height * 1.6)
                                                .min(resp.rect.height());
                                            let r = egui::Rect::from_min_max(
                                                egui::pos2(
                                                    resp.rect.left(),
                                                    resp.rect.bottom() - h,
                                                ),
                                                resp.rect.right_bottom(),
                                            );
                                            paint_fade(ui.painter(), r, p.highlight, false);
                                        }
                                    };
                                    if cut.is_some() {
                                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                            draw(ui);
                                            ui.add_space(theme::SPACE_XXS);
                                            let label = if open_long {
                                                "Mostrar menos".to_string()
                                            } else {
                                                format!(
                                                    "Mostrar tudo ({})",
                                                    plural(
                                                        shown.lines().count(),
                                                        "linha",
                                                        "linhas"
                                                    )
                                                )
                                            };
                                            if text_link(ui, &label, theme::FS_SMALL, &p).clicked()
                                            {
                                                ui.data_mut(|d| d.insert_temp(long_id, !open_long));
                                            }
                                        });
                                    } else {
                                        draw(ui);
                                    }
                                })
                                .response
                                .rect
                        })
                        .inner;
                    mark(ui, i, bubble);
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
                    // Cabeçalho estável do assistente quando há modelo no turno: evita salto de
                    // layout ao encerrar a resposta e separa visualmente o pedido do usuário da
                    // fala do agente.
                    let names_model = !model.is_empty();
                    // As ações ficam ao lado do balão, sem linha própria; só numa coluna estreita
                    // demais para isso elas descem para a linha de baixo, que então existe sempre.
                    let origin = ui.cursor().min;
                    let floats = bubble.left() - origin.x >= MSG_ACTIONS_W + theme::SPACE_M;
                    let shown = if !floats || names_model { 1.0 } else { 0.0 };
                    let row = egui::Rect::from_min_size(origin, Vec2::new(avail_w, MODEL_ROW_H));
                    let area = if floats {
                        // Na altura da última linha do balão (no meio dele, se for de uma linha só).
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
                    // À esquerda, abrindo a resposta que vem embaixo: quem respondeu (o modelo daquele turno).
                    let who_t = if floats || names_model { shown } else { 0.0 };
                    if who_t > 0.0 && !model.is_empty() {
                        let ink = p.text3.gamma_multiply(who_t);
                        let mark = egui::Rect::from_center_size(
                            egui::pos2(row.left() + 7.0, row.center().y),
                            Vec2::splat(14.0),
                        );
                        paint_agent_mark(ui.painter(), mark, AgentKind::Slim, ink);
                        // Turno em andamento: um arco gira sobre o anel (parado com "Reduzir animações").
                        if live && !reduce {
                            let turn = (ui.input(|inp| inp.time) * LOGO_SPIN_HZ).fract() as f32;
                            paint_logo_arc(
                                ui.painter(),
                                mark.center(),
                                mark.width() * 0.5,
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
                        let max_w = (area.right() - row.left() - 20.0 - taken)
                            .max(60.0)
                            .min(avail_w - 20.0);
                        let label = answer_label(model, &cur_model);
                        let r = paint_elided(
                            ui.painter(),
                            egui::pos2(row.left() + 20.0, row.center().y),
                            &label,
                            FontId::proportional(theme::FS_SMALL),
                            ink,
                            max_w,
                        );
                        let who = ui.interact(
                            mark.union(r),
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
                        let mut bar = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(area)
                                .layout(Layout::right_to_left(Align::Center)),
                        );
                        bar.multiply_opacity(t);
                        bar.spacing_mut().item_spacing.x = MSG_ACTIONS_GAP;
                        if bar_icon(&mut bar, "✎", "Editar e reenviar", &p).clicked() {
                            edit = Some(text.clone());
                        }
                        if can_rewind
                            && bar_icon(&mut bar, "↩", "Voltar a este turno", &p).clicked()
                        {
                            rewind_req = Some((i, text.clone()));
                        }
                        if bar_icon(&mut bar, "⧉", "Copiar", &p).clicked() {
                            bar.ctx().copy_text(text.clone());
                            copied = true;
                        }
                    }
                    ui.add_space(egui::lerp(
                        theme::SPACE_M
                            ..=MODEL_ROW_H + ui.spacing().item_spacing.y + den.after_model,
                        shown,
                    ));
                    if !near && t == 0.0 && !live && enter >= 1.0 && shown.fract() == 0.0 {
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
                        && matches!(
                            msgs.get(i + 1),
                            Some(Msg::Tool { .. } | Msg::Thinking { .. })
                        )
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
                    // Narração no meio do turno: corpo ligeiramente menor (FS_UI) e cor suavizada
                    // (`p.text2`) para a resposta final (`FS_READ`, `p.ink`) saltar aos olhos.
                    let dim = anim(ui, Id::unique(("narracao", sid, i)), narration);
                    let pal = if dim > 0.0 {
                        Palette {
                            ink: p.ink.lerp_to_gamma(p.text2, dim),
                            ..p
                        }
                    } else {
                        p
                    };
                    let font_sz = theme::FS_READ;
                    let line_h = den.line_height;
                    let md = MdStyle::of(&den, font_sz, line_h);
                    // Resposta chegando: as letras aparecem num ritmo constante (que acelera se o
                    // texto que chegou ficar para trás), e continuam depois do fim até alcançá-lo.
                    let id = Id::unique(("chegou", sid, i));
                    let prev = if reduce {
                        None
                    } else {
                        ui.data(|d| d.get_temp::<(f32, f64)>(id))
                    };
                    if streaming || prev.is_some() {
                        let now_t = ui.input(|inp| inp.time);
                        let reset_stream = self.tcache.stream_md.as_ref().is_none_or(|s| {
                            s.sid != sid || s.msg_idx != i || text.len() < s.counted_bytes
                        });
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
                        if state.counted_bytes < text.len()
                            && text.is_char_boundary(state.counted_bytes)
                        {
                            state.counted_chars += text[state.counted_bytes..].chars().count();
                            state.counted_bytes = text.len();
                        } else if state.counted_bytes != text.len() {
                            state.counted_chars = text.chars().count();
                            state.counted_bytes = text.len();
                        }
                        let total = state.counted_chars;
                        let mut shown_n = total;
                        if !reduce && (streaming || prev.is_some_and(|(n, _)| (n as usize) < total))
                        {
                            let next = match prev {
                                Some((n, last)) => reveal_step(n, total, (now_t - last) as f32),
                                None => initial_reveal_step(total),
                            };
                            ui.data_mut(|d| d.insert_temp(id, (next, now_t)));
                            shown_n = next as usize;
                            // Só repinta enquanto há letras por mostrar: com tudo à vista, quem acorda a
                            // tela é o texto novo chegando (e o cursor, devagar).
                            if shown_n < total {
                                // No máximo 60 quadros por segundo (10 sem foco): o passo da
                                // revelação segue o tempo decorrido, então a velocidade não muda.
                                let focused = ui.input(|i| i.focused);
                                ui.ctx().request_repaint_after(Duration::from_millis(
                                    if focused { 16 } else { 100 },
                                ));
                            }
                        }
                        let revealing = !reduce && shown_n < total;
                        if streaming || revealing {
                            let since = ui.data_mut(|d| {
                                *d.get_temp_mut_or_insert_with(id.with("desde"), || now_t)
                            });
                            let t = if reduce {
                                1.0
                            } else {
                                anim_progress(ui.ctx(), since, PAGE_ANIM_S)
                            };
                            // Cursor parado enquanto o texto corre; com o agente quieto, respira suave em alpha.
                            let grew = id.with("cresceu");
                            let (len, at) = ui
                                .data(|d| d.get_temp::<(usize, f64)>(grew))
                                .unwrap_or((0, now_t));
                            if len != total {
                                ui.data_mut(|d| d.insert_temp(grew, (total, now_t)));
                            }
                            let flowing = revealing || len != total || now_t - at < CARET_HOLD_S;
                            let caret_alpha = if reduce {
                                0.75
                            } else if flowing {
                                0.90
                            } else {
                                let phase = ((now_t - at) * CARET_BLINK_HZ * std::f64::consts::TAU)
                                    .cos() as f32;
                                0.30 + 0.60 * (0.5 + 0.5 * phase)
                            };
                            let shown_bytes = if shown_n >= total {
                                text.len()
                            } else if shown_n >= state.last_shown_chars
                                && state.last_shown_bytes <= text.len()
                                && text.is_char_boundary(state.last_shown_bytes)
                            {
                                let extra = shown_n - state.last_shown_chars;
                                let b = text[state.last_shown_bytes..]
                                    .char_indices()
                                    .nth(extra)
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
                            if state.stable_bytes > shown_bytes
                                || !text.is_char_boundary(state.stable_bytes)
                            {
                                state.stable_bytes = 0;
                                state.stable_blocks.clear();
                            }
                            let tail_sanitized =
                                sanitize_streaming_tail(&text[state.stable_bytes..shown_bytes]);
                            let split = find_stable_md_split_from(tail_sanitized, 0);
                            if split > 0 {
                                state
                                    .stable_blocks
                                    .extend(md_blocks(&tail_sanitized[..split]));
                                state.stable_bytes += split;
                            }
                            let tail = &tail_sanitized[split..];
                            let tail_blocks = md_blocks(tail);
                            let post_tool_phase =
                                live_post_assistant_phase(self.activity.get(&sid));
                            let caret_ok = streaming
                                && post_tool_phase.is_none()
                                && !matches!(
                                    tail_blocks.last(),
                                    Some(MdBlock::Table { .. } | MdBlock::Rule)
                                );
                            if caret_ok {
                                ui.data_mut(|d| {
                                    d.insert_temp::<Option<egui::Rect>>(caret_sink_id(), None)
                                });
                            }
                            let fallback_pos = ui.cursor().min;
                            ui.scope(|ui| {
                                ui.multiply_opacity(stream_fade_opacity(t));
                                if !state.stable_blocks.is_empty() {
                                    markdown_lite_blocks_styled(
                                        ui,
                                        &state.stable_blocks,
                                        &pal,
                                        0,
                                        tail_blocks.first(),
                                        md,
                                    );
                                }
                                if !tail_blocks.is_empty() {
                                    markdown_lite_blocks_styled(
                                        ui,
                                        &tail_blocks,
                                        &pal,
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
                                    .data_mut(|d| {
                                        d.remove_temp::<Option<egui::Rect>>(caret_sink_id())
                                    })
                                    .flatten();
                                let caret_h = font_sz * 1.05;
                                let caret_rect = match caret_pos {
                                    Some(r) => {
                                        let cy = r.center().y;
                                        egui::Rect::from_min_size(
                                            egui::pos2(r.right() + 2.0, cy - caret_h / 2.0),
                                            Vec2::new(2.0, caret_h),
                                        )
                                    }
                                    None => egui::Rect::from_min_size(
                                        egui::pos2(fallback_pos.x, fallback_pos.y + 2.0),
                                        Vec2::new(2.0, caret_h),
                                    ),
                                };
                                ui.painter().rect_filled(
                                    caret_rect,
                                    CornerRadius::same(theme::RADIUS_XXS),
                                    pal.ink.gamma_multiply(caret_alpha * t),
                                );
                            }
                            if !reduce {
                                // Parado: respiração suave a 30 Hz. Correndo: acorda quando a pausa do cursor aceso acaba.
                                let wait = if flowing { CARET_HOLD_S } else { 0.033 };
                                ui.ctx()
                                    .request_repaint_after(Duration::from_secs_f64(wait));
                            }
                            ui.add_space(theme::SPACE_XS);
                            i += 1;
                            continue;
                        }
                        if prev.is_some() {
                            ui.data_mut(|d| d.remove::<(f32, f64)>(id));
                        }
                    }
                    if self
                        .tcache
                        .stream_md
                        .as_ref()
                        .is_some_and(|s| s.sid == sid && s.msg_idx == i)
                    {
                        self.tcache.stream_md = None;
                    }
                    // Resposta longa (a final do turno): culling de viewport ANTES de analisar o Markdown.
                    let avail_w = ui.available_width();
                    let len = text.len();
                    let sig = fast_msg_sig(text);
                    let fold_id = Id::unique(("resposta-recolhida", sid, i));
                    let tops_id = Id::unique(("titulos-da-resposta", sid, i));
                    let folded_pref = focus_hit != Some(i)
                        && ui.data(|d| d.get_temp::<bool>(fold_id)).unwrap_or(false);
                    let mflags = HeightEntry::flags(folded_pref, compact, narration);
                    let r = if let Some(ch) = self
                        .tcache
                        .msg_heights
                        .get(&(sid, i))
                        .and_then(|e| e.get(len, sig, mflags, avail_w))
                        && !(focus_hit == Some(i) && scroll_hit)
                        && {
                            let top = ui.cursor().top();
                            let clip = ui.clip_rect().expand(160.0);
                            top > clip.bottom() || top + ch < clip.top()
                        } {
                        ui.allocate_exact_size(Vec2::new(avail_w, ch), Sense::hover())
                            .0
                    } else {
                        let scope_r = ui
                            .scope(|ui| {
                                // Só as grandes passam pela conta (o texto curto nunca chega a 24 blocos).
                                let parsed = (len > 1200 && !narration)
                                    .then(|| md_blocks_cached(&mut self.tcache.md, text));
                                let blocks: &[MdBlock] = parsed.as_deref().unwrap_or(&[]);
                                let long = parsed.is_some() && long_reply(text, blocks);
                                let folded = long && folded_pref;
                                let mut jump: Option<usize> = None;
                                if long {
                                    let heads: Vec<(u8, &str)> = blocks
                                        .iter()
                                        .filter_map(|b| {
                                            if let MdBlock::Heading { level, text } = b {
                                                Some((*level, text.as_str()))
                                            } else {
                                                None
                                            }
                                        })
                                        .collect();
                                    egui::Frame::new()
                                        .fill(p.surface)
                                        .stroke(Stroke::new(1.0, p.border))
                                        .corner_radius(CornerRadius::same(theme::RADIUS_S))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.set_width((avail_w.min(theme::PROSE_MAX) - 20.0).max(120.0));
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(10.0, 4.0);
                                                if heads.len() >= 3 && !folded {
                                                    ui.label(
                                                        RichText::new("Nesta resposta")
                                                            .font(theme::medium(theme::FS_CAPTION))
                                                            .color(p.text3),
                                                    );
                                                    for (k, (lv, h)) in heads.iter().enumerate() {
                                                        let prefix = if *lv >= 3 { "↳ " } else { "" };
                                                        let item = format!("{prefix}{}", elide_chars(h, 40));
                                                        if text_link(ui, &item, theme::FS_SMALL, &p)
                                                            .on_hover_text("Ir para esta parte")
                                                            .clicked()
                                                        {
                                                            jump = Some(k);
                                                        }
                                                    }
                                                }
                                                let label = if folded {
                                                    "Mostrar a resposta inteira"
                                                } else {
                                                    "Recolher"
                                                };
                                                if text_link(ui, label, theme::FS_SMALL, &p).clicked() {
                                                    ui.data_mut(|d| d.insert_temp(fold_id, !folded));
                                                }
                                            });
                                        });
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
                                        md,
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
                                            ui.data_mut(|d| d.insert_temp(fold_id, false));
                                        }
                                    });
                                } else {
                                    if long {
                                        ui.data_mut(|d| {
                                            d.insert_temp(heading_sink_id(), Vec::<f32>::new())
                                        });
                                    }
                                    if let Some(blocks) = &parsed {
                                        markdown_lite_blocks_styled(ui, blocks, &pal, 0, None, md);
                                    } else {
                                        markdown_lite_cached_styled(
                                            ui,
                                            text,
                                            &pal,
                                            &mut self.tcache.md,
                                            md,
                                        );
                                    }
                                    // Onde ficou cada título (para o índice), relativo ao começo da resposta.
                                    if long
                                        && let Some(tops) = ui.data_mut(|d| {
                                            d.remove_temp::<Vec<f32>>(heading_sink_id())
                                        })
                                        && !tops.is_empty()
                                    {
                                        let offs: Vec<f32> =
                                            tops.iter().map(|t| t - md_top).collect();
                                        ui.data_mut(|d| d.insert_temp(tops_id, offs));
                                    }
                                }
                            })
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
                    mark(ui, i, r);
                    reply = Some((i, r));
                    // Narração aproxima-se do bloco de passos que introduz; resposta final ganha respiro antes do cartão de mudanças.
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
                    // Divisor discreto de mudança de modo quando a pessoa optou por continuar na mesma conversa.
                    if !*is_error && let Some(mode_name) = mode_switch_label(text) {
                        ui.add_space(theme::SPACE_S);
                        let (r, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 20.0),
                            Sense::hover(),
                        );
                        let caption = format!("Alternou para {mode_name}");
                        let font = FontId::proportional(theme::FS_CAPTION);
                        let g = ui
                            .painter()
                            .layout_no_wrap(caption, font, Color32::PLACEHOLDER);
                        let is_code = mode_name == "Code Mode";
                        let pill_w = g.size().x + if is_code { 16.0 } else { 0.0 };
                        let mid = r.center();
                        let left_end = (mid.x - pill_w / 2.0 - 10.0).max(r.left());
                        let right_start = (mid.x + pill_w / 2.0 + 10.0).min(r.right());
                        if left_end > r.left() + 8.0 {
                            ui.painter().hline(
                                r.left()..=left_end,
                                mid.y,
                                Stroke::new(1.0, p.border),
                            );
                        }
                        if right_start < r.right() - 8.0 {
                            ui.painter().hline(
                                right_start..=r.right(),
                                mid.y,
                                Stroke::new(1.0, p.border),
                            );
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
                        ui.painter()
                            .galley(egui::pos2(tx, mid.y - g.size().y / 2.0), g, p.text3);
                        ui.add_space(theme::SPACE_XS);
                        i += 1;
                        continue;
                    }
                    // O que foi junto com a mensagem: etiquetas, uma por arquivo ou comando.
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
                    // Aviso de um comando em segundo plano: uma linha de passo, nunca o fim do turno.
                    if !*is_error && let Some(job) = job_notice(text) {
                        let target = format!("{} · {}", job.id, job.outcome);
                        let took = job.secs.map(fmt_secs).unwrap_or_default();
                        // Recuado como os passos de um bloco (12 px para dentro): o ícone cai na mesma coluna.
                        let step = StepRow {
                            glyph: ">_",
                            verb: "Segundo plano",
                            target: &target,
                            prose: false,
                            error: job.failed,
                            recovered: false,
                            running: false,
                            took: &took,
                            stats: None,
                            enter: 1.0,
                            flash: 0.0,
                            indent: 12.0,
                            note: None,
                            share: 0.0,
                            slow: false,
                            row_h: den.tool_row_h,
                            chevron: None,
                            open_file: None,
                        };
                        if tool_row(ui, &p, step).resp.on_hover_text("Comando que o agente deixou em segundo plano. Clique para ver a saída.").clicked() {
                            job_out = Some(job.id.to_string());
                        }
                        ui.add_space(theme::SPACE_XS);
                        i += 1;
                        continue;
                    }
                    let c = if *is_error { p.danger } else { p.text3 };
                    // O mesmo erro repetido logo em seguida vira um cartão só, com a contagem.
                    let reps = if *is_error {
                        msgs[i + 1..].iter().take_while(|m| matches!(m, Msg::Status { text: t, is_error: true, .. } if t == text)).count()
                    } else {
                        0
                    };
                    // Os avisos de job que chegam depois não tiram do status o papel de fim do turno.
                    let last_of_turn = msgs[i + 1 + reps..]
                        .iter()
                        .take_while(|m| !matches!(m, Msg::User { .. }))
                        .all(|m| matches!(m, Msg::Status { text, is_error: false, .. } if is_aside(text)));
                    let ago =
                        (*at_ms > 0).then(|| match store::relative_time(*at_ms, now).as_str() {
                            "agora" => "agora".to_string(),
                            t => format!("há {t}"),
                        });
                    // A linha do fim entra clareando; as ações aparecem por um instante e depois
                    // só com o mouse por perto.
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
                    let fresh_relevant =
                        !reduce && !*is_error && last_of_turn && !running && reply.is_some();
                    let fresh = if !fresh_relevant {
                        0.0
                    } else if age < ACTIONS_SHOWN_S {
                        1.0
                    } else {
                        (1.0 - (age - ACTIONS_SHOWN_S) / theme::MOTION_PAGE).clamp(0.0, 1.0)
                    };
                    if enter < 1.0 {
                        ui.ctx().request_repaint();
                    } else if fresh_relevant && age < ACTIONS_SHOWN_S {
                        ui.ctx()
                            .request_repaint_after(Duration::from_secs_f32((ACTIONS_SHOWN_S - age).max(0.01)));
                    } else if fresh > 0.0 {
                        ui.ctx().request_repaint();
                    }
                    // Arquivos que este turno editou (sem os passos que falharam) e as linhas de cada um.
                    let mut files: Vec<TurnFile> = Vec::new();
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
                                add_turn_files(&mut files, &f.files, f.stats);
                            }
                        }
                    }
                    let row_w = ui.available_width();
                    // "Concluído" abre (ou fecha) os passos daquele turno; o tempo e a contagem ficam
                    // só no cabeçalho do bloco.
                    let shown = done_label(text, work_start.is_some());
                    let tip = match (&ago, work_start.is_some()) {
                        (Some(a), true) => format!("Mostra os passos. Terminou {a}."),
                        (None, true) => "Mostra os passos.".to_string(),
                        (Some(a), false) => format!("Terminou {a}"),
                        (None, false) => String::new(),
                    };
                    // Com arquivos mudados, o fim do turno vai no cabeçalho do cartão ("Concluído ·
                    // 1 arquivo alterado"), sem uma linha só para ele.
                    let in_card = !files.is_empty() && hosts_changes_card(msgs, i, running);
                    // Com passos, o cabeçalho do bloco já diz que o turno terminou ("trabalhou por
                    // 42 s, 4 passos"): o "Concluído" sozinho não ganha uma linha para repetir isso.
                    let merged = !*is_error && !in_card && work_start.is_some() && shown == DONE;
                    // O estado do git de cada arquivo (A, M, D), quando já se sabe.
                    // Só perto da tela: o git não precisa ser lido para um cartão que ninguém vê.
                    let near = ui.clip_rect().expand(400.0).contains(ui.cursor().min);
                    let marks = if in_card && near {
                        self.turn_file_marks(ui.ctx(), sid, &files)
                    } else {
                        Vec::new()
                    };
                    let srow = if in_card && !*is_error {
                        let out = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            let lead = CardLead {
                                text: &shown,
                                color: c,
                                tip: &tip,
                                toggles: work_start.is_some(),
                            };
                            changes_card(
                                ui,
                                &p,
                                Id::unique(("mudancas-do-turno", sid, i)),
                                &files,
                                &marks,
                                Some(lead),
                                |ui| self.turn_review_foot(ui, sid, i),
                            )
                        });
                        let (pick, head) = out.inner;
                        match pick {
                            Some(CardPick::File(f)) => open_file = Some(f),
                            Some(CardPick::All) => open_changes = true,
                            Some(CardPick::Lead) => toggle_work = work_start,
                            Some(CardPick::Review) => review_turn = Some(i),
                            None => {}
                        }
                        head
                    } else if merged {
                        // As ações da resposta flutuam no respiro antes do próximo pedido só quando
                        // o vão comporta a linha inteira com folga (evita sobrepor no modo compacto).
                        let size = Vec2::new(row_w, REPLY_ACTIONS_H);
                        let fits_in_gap = matches!(msgs.get(i + 1), Some(Msg::User { .. }))
                            && den.turn_gap >= REPLY_ACTIONS_H + theme::SPACE_S;
                        if fits_in_gap {
                            egui::Rect::from_min_size(ui.cursor().min, size)
                        } else {
                            ui.allocate_exact_size(size, Sense::hover()).0
                        }
                    } else {
                        let row = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            if *is_error {
                                // Erro: um cartão neutro na largura da conversa. No alto, o ícone (a única
                                // peça em cor), o título e há quanto tempo; embaixo, alinhados ao título,
                                // o detalhe técnico e "Tentar de novo".
                                let (title, detail) = error_parts(text);
                                let kind = error_kind(text);
                                let can_retry = last_of_turn && !running && turn_user.is_some();
                                let turn_model = turn_user.and_then(|u| match &msgs[u] {
                                    Msg::User { model, .. } => Some(model.as_str()),
                                    _ => None,
                                });
                                let right = match (reps, &ago) {
                                    (0, a) => a.clone(),
                                    (n, Some(a)) => Some(format!("{}× · {a}", n + 1)),
                                    (n, None) => Some(format!("{}×", n + 1)),
                                };
                                notice_card_tinted(ui, &p, Some(p.danger), |ui| {
                                    notice_head(ui, &p, "alert", p.danger, &title, right.as_deref());
                                    notice_body(ui, |ui| {
                                        if !detail.is_empty() {
                                            notice_error_detail(ui, &p, Id::unique(("erro-detalhe", sid, i)), &detail);
                                        }
                                        ui.add_space(theme::SPACE_XS);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            // A saída que cada tipo de erro pede, antes de tentar de novo.
                                            // `Kind::Soft` evita clarão branco no escuro mantendo destaque claro no claro.
                                            let own_action = matches!(kind, ErrorKind::Login) || (matches!(kind, ErrorKind::Context) && can_retry);
                                            let soft_icon = if p.dark { p.ink } else { p.page };
                                            match kind {
                                                ErrorKind::Login if Btn::new("Conectar provedor", Kind::Soft).small().icon("plug", soft_icon).show(ui, &p).on_hover_text("Abre Configurações → Provedores").clicked() => {
                                                    open_providers = true;
                                                }
                                                ErrorKind::Context if can_retry && Btn::new("Resumir a conversa", Kind::Soft).small().show(ui, &p).on_hover_text("Roda /compact: resume o histórico para caber na janela do modelo").clicked() => {
                                                    retry = Some(COMPACT_COMMAND.to_string());
                                                }
                                                _ => {}
                                            }
                                            if can_retry {
                                                // Limite de uso: o botão espera o tempo que o provedor pediu.
                                                let wait = match kind {
                                                    ErrorKind::Limit(secs) if *at_ms > 0 => (*at_ms + secs * 1000).saturating_sub(now),
                                                    _ => 0,
                                                };
                                                let label = if wait > 0 { format!("Tentar de novo em {}", fmt_secs(wait.div_ceil(1000))) } else { "Tentar de novo".to_string() };
                                                if wait > 0 {
                                                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                                                }
                                                // Esperando o tempo do limite, o principal fica desligado (fundo neutro): o ícone acompanha o texto apagado.
                                                let (kind_btn, icon_c) = if own_action { (Kind::Secondary, p.text2) } else if wait > 0 { (Kind::Soft, p.text3) } else { (Kind::Soft, soft_icon) };
                                                let btn = Btn::new(&label, kind_btn).small().icon("↻", icon_c).enabled(wait == 0);
                                                if btn.show(ui, &p).on_hover_text("Manda a mesma mensagem outra vez").clicked()
                                                    && let Some(u) = turn_user
                                                    && let Msg::User { text: asked, .. } = &msgs[u]
                                                {
                                                    retry = Some(asked.clone());
                                                }
                                            }
                                            if icon_link(ui, "⧉", "Copiar detalhes", &p).on_hover_text("Copia o erro com o modelo e a hora, para colar numa issue").clicked() {
                                                ui.ctx().copy_text(error_report(text, turn_model.unwrap_or(""), *at_ms, now, offset));
                                                error_copied = true;
                                            }
                                        });
                                    });
                                });
                                return;
                            }
                            ui.horizontal(|ui| {
                                ui.set_min_height(20.0);
                                let label = ui.add(egui::Label::new(RichText::new(&shown).size(theme::FS_SMALL).color(c)).wrap().sense(if work_start.is_some() { Sense::click() } else { Sense::hover() }));
                                if let Some(ws) = work_start {
                                    if label.hovered() {
                                        let r = label.rect;
                                        ui.painter().hline(r.x_range(), r.bottom() - 1.0, Stroke::new(1.0, c));
                                    }
                                    if label.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&tip).clicked() {
                                        toggle_work = Some(ws);
                                    }
                                } else if !tip.is_empty() {
                                    label.on_hover_text(&tip);
                                }
                            });
                        });
                        // O que sobra à direita do texto do status: é onde as ações da resposta cabem.
                        let r = row.response.rect;
                        let right = r.left() + row_w;
                        egui::Rect::from_min_max(
                            egui::pos2((r.right() + ACTIONS_GAP).min(right), r.top()),
                            egui::pos2(right, r.bottom()),
                        )
                    };
                    // Turno que parou com erro depois de mudar arquivos: o cartão vem embaixo do erro.
                    if *is_error && in_card {
                        let out = ui.scope(|ui| {
                            ui.multiply_opacity(enter);
                            changes_card(
                                ui,
                                &p,
                                Id::unique(("mudancas-do-turno", sid, i)),
                                &files,
                                &marks,
                                None,
                                |ui| self.turn_review_foot(ui, sid, i),
                            )
                        });
                        match out.inner.0 {
                            Some(CardPick::File(f)) => open_file = Some(f),
                            Some(CardPick::All) => open_changes = true,
                            Some(CardPick::Lead) => toggle_work = work_start,
                            Some(CardPick::Review) => review_turn = Some(i),
                            None => {}
                        }
                    }
                    // Ações da resposta: aparecem ao passar o mouse pela resposta ou pelo status dela.
                    if let (false, true, false, Some((_, rr))) =
                        (*is_error, last_of_turn, running, reply)
                    {
                        // As ações dividem a linha com o status. Sem lugar ao lado dele (coluna
                        // estreita, status longo), encolhem em vez de pintar por cima: sai a hora,
                        // depois os rótulos; sem lugar nem para os ícones, ganham uma linha própria
                        // (reservada sempre, para nada pular ao passar o mouse).
                        let fit = ActionsFit::of(srow.width());
                        let srow = if fit == ActionsFit::None {
                            ui.allocate_exact_size(
                                Vec2::new(row_w, REPLY_ACTIONS_H),
                                Sense::hover(),
                            )
                            .0
                        } else {
                            srow
                        };
                        let fit = if fit == ActionsFit::None {
                            ActionsFit::of(srow.width())
                        } else {
                            fit
                        };
                        let hover = anim(
                            ui,
                            Id::unique(("acoes-resposta", sid, i)),
                            ui.rect_contains_pointer(rr.union(srow)),
                        );
                        let t = hover.max(0.38).max(if reduce { 0.0 } else { fresh * enter });
                        if t > 0.0 {
                            let mut bar = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(srow)
                                    .layout(Layout::right_to_left(Align::Center)),
                            );
                            bar.multiply_opacity(t);
                            bar.spacing_mut().item_spacing.x = 2.0;
                            let labeled = fit >= ActionsFit::Labeled;
                            // Só o ícone: o nome vai na dica, que `bar_icon` já põe.
                            let action = |bar: &mut Ui, glyph: &str, name: &str, tip: &str| match (
                                labeled,
                                tip.is_empty(),
                            ) {
                                (false, _) => bar_icon(bar, glyph, name, &p),
                                (true, true) => icon_link(bar, glyph, name, &p),
                                (true, false) => icon_link(bar, glyph, name, &p).on_hover_text(tip),
                            };
                            if let Some(u) = turn_user
                                && let Msg::User { text: asked, .. } = &msgs[u]
                                && action(
                                    &mut bar,
                                    "↻",
                                    "Tentar de novo",
                                    "Manda a mesma mensagem outra vez",
                                )
                                .clicked()
                            {
                                retry = Some(asked.clone());
                            }
                            if let Some((ri, _)) = reply
                                && let Msg::Assistant { text: answer } = &msgs[ri]
                                && action(&mut bar, "⧉", "Copiar resposta", "").clicked()
                            {
                                bar.ctx().copy_text(answer.clone());
                                reply_copied = true;
                            }
                            // Quando a resposta chegou (a resposta não guarda a hora; vale o que veio logo depois).
                            if fit == ActionsFit::Timed
                                && let Some((ri, _)) = reply
                                && let Some(at) = reply_time(msgs, ri)
                            {
                                bar.add_space(theme::SPACE_S);
                                bar.label(
                                    RichText::new(format!(
                                        "Respondida {}",
                                        when_label(at, now, offset)
                                    ))
                                    .size(theme::FS_CAPTION)
                                    .color(p.text3),
                                );
                            }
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
                    // Passos seguidos viram um bloco "Trabalhou por Xs", como no original.
                    let start = i;
                    while i < msgs.len()
                        && matches!(msgs[i], Msg::Tool { .. } | Msg::Thinking { .. })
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
                    let lead = pending_lead_in.take();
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
                    );
                }
            }
        }
        if let Some((k, top)) = open_seg.take() {
            layout.segs[k].measured(turn_w, ui.cursor().top() - top);
        }
        // Sem passos ainda — ou logo após uma narração do agente quando o provedor já entrou em
        // preparação de ferramenta / escrita de arquivo / raciocínio: mostra o bloco vivo em vez de
        // parecer que o agente parou.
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
            );
        }
        // ⌥↑ / ⌥↓: o pedido anterior ou o próximo, a partir do alto da tela. Com o campo de mensagem
        // em foco, só se ele estiver vazio (lá o ⌥↑ anda pelo texto).
        let focus = ui.memory(|m| m.focused());
        if focus.is_none() || (focus == Some(composer_id()) && self.composer.trim().is_empty()) {
            let (up, down) = ui.input_mut(|inp| {
                (
                    inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp),
                    inp.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown),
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
        }
        ui.spacing_mut().item_spacing = spacing_before;
        if self.tcache.turn_layout.len() >= TURN_LAYOUTS_MAX {
            self.tcache.turn_layout.clear();
        }
        self.tcache.turn_layout.insert(sid, layout);
        // Daqui em diante a sessão pode ser alterada (reenviar, abrir outra): solta a leitura.
        drop(sess);
        if let Some(target_sid) = jump_to_session {
            self.select_session(target_sid);
        }
        if copied {
            self.toast_with("Mensagem copiada.", ToastIcon::Ok, None);
        }
        if reply_copied {
            self.toast_with("Resposta copiada.", ToastIcon::Ok, None);
        }
        if let Some(start) = toggle_work {
            // O mesmo id que o bloco de passos usa (desenhado neste mesmo Ui).
            let id = ui.make_persistent_id(("work", sid, start));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            );
            state.toggle(ui);
            state.store(ui.ctx());
            self.user_toggled_work.insert((sid, start));
        }
        if let Some(text) = retry {
            self.send(sid, text);
        }
        if let Some(msg_idx) = review_turn {
            self.request_turn_review(sid, msg_idx, None);
        }
        if let Some(f) = open_file {
            self.show_file_diff(ui.ctx(), sid, &f);
        } else if open_changes {
            self.store.settings.show_workspace = true;
            self.ws.tab = Some(WsTab::Changes);
            self.ws.changes.at = None;
            self.mark_dirty();
        }
        if let Some(text) = edit {
            // O texto volta para o campo, pronto para ajustar e mandar de novo.
            self.composer = text;
            ui.memory_mut(|m| m.request_focus(composer_id()));
        }
        if let Some((msg_idx, text)) = rewind_req {
            let info = self
                .store
                .session(sid)
                .and_then(|s| Some((self.run_cwd(s)?, s.agent_session.clone()?)));
            if let Some((cwd, agent_sid)) = info {
                let turns = crate::slim::session_turns(&cwd, &agent_sid);
                let user_ord = self
                    .store
                    .session(sid)
                    .map(|s| {
                        s.messages[..msg_idx]
                            .iter()
                            .filter(|m| matches!(m, Msg::User { .. }))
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
                if let Some(turn) = picked {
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
                } else {
                    self.toast(
                        "Turno ainda não está salvo ou não finalizado no histórico do Slim.",
                    );
                }
            }
        }
        if let Some(cmd) = ui.data_mut(|d| d.remove_temp::<String>(terminal_request_id())) {
            self.take_to_terminal(ui.ctx(), cmd);
        }
        if let Some(file) = ui.data_mut(|d| d.remove_temp::<String>(file_request_id())) {
            self.open_project_file(ui.ctx(), sid, &file);
        }
        if open_providers {
            self.open_providers();
        }
        if error_copied {
            self.toast_with("Detalhes do erro copiados.", ToastIcon::Ok, None);
        }
        // "Ver saída" de um job: a resposta do Slim entra na conversa como um passo.
        if let Some(job) = job_out {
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
        // "Pedir para corrigir" num passo que falhou.
        if let Some(text) = ui.data_mut(|d| d.remove_temp::<String>(fix_request_id())) {
            self.send(sid, text);
        }
        ui.data_mut(|d| d.remove::<String>(find_highlight_id()));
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
            if self.ws_saved.len() >= 4 && !self.ws_saved.contains_key(&old_pid)
                && let Some(&evict_pid) = self.ws_saved.keys().next()
            {
                self.ws_saved.remove(&evict_pid);
            }
            self.ws_saved.insert(old_pid, prev);
        }
        self.ws.project = Some(pid);
    }

    /// Abre no painel do projeto (aba Arquivos) um arquivo citado na conversa.
    /// Caminhos absolutos existentes (ou `~/…`) abrem diretamente na prévia; caminhos relativos
    /// ficam restritos à pasta do projeto (com fallback para sufixo único no índice do projeto).
    pub(in crate::app) fn open_project_file(&mut self, ctx: &egui::Context, sid: u64, rel: &str) {
        let Some((pid, root)) = self
            .store
            .session(sid)
            .and_then(|s| Some((s.project_id, self.run_cwd(s)?)))
        else {
            return;
        };
        let expanded: PathBuf = if let Some(rest) = rel.strip_prefix("~/")
            && let Some(home) = std::env::var_os("HOME")
        {
            PathBuf::from(home).join(rest)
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
                let fallback = self
                    .ws
                    .tree
                    .all_files
                    .as_ref()
                    .and_then(|list| {
                        list.iter()
                            .find(|p| *p == clean || p.ends_with(&suffix))
                            .map(|p| root.join(p))
                    })
                    .filter(|p| p.is_file() && is_inside(p));
                let Some(found) = fallback else {
                    self.toast(format!("Não achei {rel} na pasta do projeto."));
                    return;
                };
                found
            }
        };
        self.switch_ws_project(pid);
        self.store.settings.show_workspace = true;
        self.ws.tab = Some(WsTab::Files);
        self.open_preview(ctx, &full);
        self.mark_dirty();
    }

    /// Põe o comando no campo do terminal do painel do projeto, com o foco nele: a pessoa confere
    /// e roda com Enter (nada roda sozinho).
    pub(in crate::app) fn take_to_terminal(&mut self, _ctx: &egui::Context, cmd: String) {
        let Some(pid) = self.selected_project_id() else {
            return;
        };
        self.switch_ws_project(pid);
        self.store.settings.show_workspace = true;
        self.swarm.ui.open = false;
        self.ws.tab = Some(WsTab::Terminal);
        self.ws.focus_term = true;
        let spawn_dir = self
            .store
            .project(pid)
            .map(|p| self.active_workspace_dir(p));
        let tabs = self.term.sessions.entry(pid).or_default();
        if tabs.is_empty()
            && let Some(dir) = spawn_dir
            && let Ok(session) = crate::terminal::TerminalSession::spawn(&dir, 24, 80)
        {
            tabs.push(session);
            self.term.errors.remove(&pid);
        }
        let idx = *self.term.active.get(&pid).unwrap_or(&0);
        let target = if idx < tabs.len() { idx } else { 0 };
        if let Some(session) = tabs.get_mut(target) {
            session.queue_text(cmd);
        }
        self.mark_dirty();
    }
}
