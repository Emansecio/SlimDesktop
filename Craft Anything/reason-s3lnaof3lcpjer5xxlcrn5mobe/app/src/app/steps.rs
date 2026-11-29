use super::*;

impl App {
    /// Bloco de passos do agente. `since` marca o começo quando ainda não há passo (o envio da mensagem).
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
    ) {
        let p = self.theme.palette;
        let first = steps
            .iter()
            .find_map(|m| match m {
                Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
                Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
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
                Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                _ => None,
            })
        };
        let secs = match (first, last) {
            (Some(a), Some(b)) => Some(b.saturating_sub(a) / 1000),
            _ => None,
        };
        let n = steps
            .iter()
            .filter(|m| matches!(m, Msg::Tool { .. }))
            .count();
        let mut unrecovered_failed = 0usize;
        let mut recovered_failed = 0usize;
        for (k, m) in steps.iter().enumerate() {
            if matches!(m, Msg::Tool { is_error: true, .. }) {
                if step_is_recovered(steps, k, turn_recovered) {
                    recovered_failed += 1;
                } else {
                    unrecovered_failed += 1;
                }
            }
        }
        let reduce = self.store.settings.reduce_motion;
        let waiting_on = if active && steps.is_empty() {
            self.turn_model(sid)
        } else {
            String::new()
        };
        let mut copied = false;
        let mut open_diff: Option<String> = None;
        let id = ui.make_persistent_id(("work", sid, start));
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, active);
        // Aberto sozinho enquanto trabalha; quando o agente termina, recolhe sozinho — a menos que
        // a pessoa já tenha clicado manualmente neste bloco.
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
        // Quando aberto, o shimmer logo embaixo já mostra a fase atual — evita repetir o texto no cabeçalho.
        let doing = active.then(|| {
            Doing::of(
                steps,
                self.activity.get(&sid).map(String::as_str),
                self.subagent_pulse(sid),
            )
        });
        let doing = doing
            .and_then(|d| {
                if state.is_open() {
                    d.beyond_steps()
                } else {
                    d.label()
                }
            })
            .map(|a| lower_first(&a));
        let base_title = work_title(active, secs, n, doing.as_deref());
        let title = match lead_in {
            Some(lead) if !lead.is_empty() && !active => {
                format!("{lead} · {}", lower_first(&base_title))
            }
            Some(lead) if !lead.is_empty() => format!("{base_title} · {}", lower_first(&lead)),
            _ => base_title,
        };
        // Fechado e pronto: o arquivo mais mexido, sem precisar abrir.
        let main = if active || n == 0 {
            None
        } else {
            self.work_main_file(sid, start, steps)
        };
        let open_f = state.openness(ui.ctx());
        let shut = 1.0 - open_f;
        let (fail_label, fail_color) = if unrecovered_failed > 0 {
            (
                Some(format!(
                    " · {}",
                    plural(unrecovered_failed, "falhou", "falharam")
                )),
                p.danger,
            )
        } else if recovered_failed > 0 {
            (
                Some(format!(
                    " · {}",
                    plural(recovered_failed, "falha recuperada", "falhas recuperadas")
                )),
                p.text3,
            )
        } else {
            (None, p.text3)
        };
        let header = ui.horizontal(|ui| {
            let font = FontId::proportional(theme::FS_UI);
            let small = FontId::proportional(theme::FS_SMALL);
            let text_w = if active {
                tabular_width(ui.painter(), &title, &font)
            } else {
                ui.painter()
                    .layout_no_wrap(title.clone(), font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x
            };
            // Falha não recuperada fica vermelha; falha recuperada no mesmo turno fica neutra/discreta.
            let fail_g = fail_label.as_ref().map(|s| {
                ui.painter()
                    .layout_no_wrap(s.clone(), font.clone(), fail_color)
            });
            let fail_w = fail_g.as_ref().map_or(0.0, |g| g.size().x);
            let file_g = main.as_ref().map(|f| {
                ui.painter()
                    .layout_no_wrap(elide_middle(f, 32), small, Color32::PLACEHOLDER)
            });
            let extra = file_g.as_ref().map_or(0.0, |g| 8.0 + g.size().x + 4.0);
            // Quando aberto, o resumo recolhe junto com `shut`: sem cauda fantasma na pílula de hover.
            let shown_extra = extra * shut;
            let (r, resp) = ui.allocate_exact_size(
                Vec2::new(
                    (text_w + fail_w + 28.0 + shown_extra).min(ui.available_width()),
                    theme::ROW_DENSE,
                ),
                Sense::click(),
            );
            let said = if unrecovered_failed > 0 {
                format!(
                    "{title}, {}",
                    plural(unrecovered_failed, "passo falhou", "passos falharam")
                )
            } else if recovered_failed > 0 {
                format!(
                    "{title}, {}",
                    plural(recovered_failed, "falha recuperada", "falhas recuperadas")
                )
            } else {
                title.clone()
            };
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, state.is_open(), &said)
            });
            let h = anim(ui, resp.id.with("hover"), resp.hovered());
            let live = anim(ui, resp.id.with("vivo"), active);
            let fill = p.hover.gamma_multiply((0.7 * live).max(h));
            if fill.a() > 0 {
                ui.painter()
                    .rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), fill);
            }
            // Seta centrada em +7 px (alinha exatamente com o anel de "Slim · Modelo" e a linha-guia).
            paint_chevron(
                ui.painter(),
                r.left_center() + Vec2::new(7.0, 0.0),
                open_f,
                p.text3.lerp_to_gamma(p.ink, h),
            );
            let c = p.text3.lerp_to_gamma(p.text2, live).lerp_to_gamma(p.ink, h);
            let fail_at = |x: f32| {
                if let Some(g) = fail_g.clone() {
                    ui.painter().galley(
                        egui::pos2(x, r.center().y - g.size().y / 2.0),
                        g,
                        fail_color,
                    );
                }
                x + fail_w
            };
            if active {
                let w = paint_tabular(
                    ui.painter(),
                    r.left_center() + Vec2::new(18.0, 0.0),
                    &title,
                    &font,
                    c,
                );
                fail_at(r.left() + 18.0 + w);
            } else {
                let t = paint_elided(
                    ui.painter(),
                    r.left_center() + Vec2::new(18.0, 0.0),
                    &title,
                    font,
                    c,
                    r.width() - 24.0 - shown_extra - fail_w,
                );
                let t_right = fail_at(t.right());
                if let Some(g) = file_g
                    && shut > 0.01
                {
                    let ink = p.text3.lerp_to_gamma(p.text2, h).gamma_multiply(shut);
                    ui.painter().galley(
                        egui::pos2(t_right + 8.0, r.center().y - g.size().y / 2.0),
                        g,
                        ink,
                    );
                }
            }
            focus_ring(ui, &resp, r, theme::ROW_RADIUS, &p);
            resp
        });
        if header.inner.clicked() {
            state.toggle(ui);
            self.user_toggled_work.insert(key);
        }
        if header.inner.has_focus() {
            if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                state.set_open(true);
                self.user_toggled_work.insert(key);
            }
            if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                state.set_open(false);
                self.user_toggled_work.insert(key);
            }
        }
        // Trabalho longo: enquanto roda, só os últimos passos; o resto dobra num resumo clicável.
        let drawn = steps.len();
        let all_id = id.with("todos");
        let show_all = ui.data(|d| d.get_temp::<bool>(all_id)).unwrap_or(false);
        let live_phase = if active {
            self.activity
                .get(&sid)
                .filter(|a| {
                    !a.starts_with("Conectando")
                        && !a.starts_with("Esperando o primeiro byte")
                        && !a.starts_with("Conexão aberta")
                })
                .map(|a| {
                    let clean = friendly_live_activity(a);
                    format!("{}…", clean.trim_end_matches(['.', '…']))
                })
        } else {
            None
        };
        let hidden = if active && !show_all && drawn > KEEP_STEPS + 1 {
            drawn - KEEP_STEPS
        } else {
            0
        };
        // Cache por (sessão, início, quantidade de passos, estado ativo/plano, hidden) + assinatura rápida de todos os passos do bloco.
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
                    h.u64(
                        ((name.len() as u64) << 40)
                            ^ ((input.len() as u64) << 24)
                            ^ ((output.as_deref().map_or(0, str::len) as u64) << 8)
                            ^ (u64::from(*is_error) << 1)
                            ^ u64::from(*ended_ms != 0),
                    );
                }
                Msg::Thinking { .. } => h.u64(1),
                _ => h.u64(0),
            }
        }
        let last_sig: u64 = h.finish_u64();
        let wg_key: super::WorkGroupKey = (sid, start, steps.len(), active, plan_visible, hidden);
        let (hidden_mask, groups, hidden_summary) =
            if let Some((sig, hm, grp, hsum)) = self.work_group_cache.get(&wg_key)
                && *sig == last_sig
            {
                (
                    std::rc::Rc::clone(hm),
                    std::rc::Rc::clone(grp),
                    hsum.clone(),
                )
            } else {
                // Deduplica `TodoWrite`: enquanto o chip do plano (`plan_part`) está visível, oculta no bloco ativo; em blocos
                // concluídos, mantém apenas o último snapshot da lista de tarefas.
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
                // Pré-calcula os grupos semânticos (Code Mode pai/filhos, edições no mesmo arquivo, exploração mista).
                let single_files: Vec<Option<String>> = steps
                    .iter()
                    .enumerate()
                    .map(|(k, m)| match m {
                        Msg::Tool { name, input, .. } if is_edit_tool(name) => {
                            let f = self.facts(sid, start + k, name, input);
                            if f.files.len() == 1 {
                                f.files.first().cloned()
                            } else {
                                None
                            }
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
                (hidden_mask, groups, hsum)
            };
        state.show_body_unindented(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(theme::SPACE_L);
                let top = ui.cursor().top();
                // A linha-guia vai do cabeçalho até o último passo, sem sobrar embaixo dele.
                let mut guide_end = top;
                ui.vertical(|ui| {
                    ui.add_space(theme::SPACE_XXS);
                    if hidden > 0 {
                        let note_str = &hidden_summary;
                        let target = format!("{} anteriores", plural(hidden, "passo", "passos"));
                        let fold = tool_row(
                            ui,
                            &p,
                            StepRow { glyph: "ok", verb: "Concluiu", target: &target, note: (!note_str.is_empty()).then_some(note_str.as_str()), row_h: den.tool_row_h, chevron: Some(0.0), ..StepRow::PLAIN },
                        );
                        guide_end = fold.resp.rect.center().y;
                        if fold.resp.on_hover_text("Clique para expandir todos os passos anteriores").clicked() {
                            ui.data_mut(|d| d.insert_temp(all_id, true));
                        }
                    }
                    let mut skip_to = 0;
                    let mut group_end = 0;
                    let mut nested_guide: Option<(f32, f32, f32)> = None;
                    let flush_nested = |ui: &mut Ui, guide: &mut Option<(f32, f32, f32)>| {
                        if let Some((gx, gtop, gbot)) = guide.take()
                            && gbot > gtop
                        {
                            ui.painter().vline(gx, gtop..=gbot, Stroke::new(1.0, p.border));
                        }
                    };
                    // O mais demorado do bloco (com 3 passos ou mais e 2 s ou mais) marca a régua dos tempos.
                    let durs: Vec<u64> = steps
                        .iter()
                        .map(|m| match m {
                            Msg::Tool { started_ms, ended_ms, output: Some(_), .. } if *started_ms > 0 => ended_ms.saturating_sub(*started_ms),
                            _ => 0,
                        })
                        .collect();
                    let max_ms = durs.iter().copied().max().unwrap_or(0);
                    let ruler = n >= 3 && max_ms >= 2000;
                    let share_of = |d: u64| if ruler { d as f32 / max_ms as f32 } else { 0.0 };
                    let tail = if active { self.live_tail.get(&sid).cloned().unwrap_or_default() } else { Vec::new() };
                    let has_subagent_step = steps.iter().any(|m| {
                        matches!(m, Msg::Tool { name, .. } if ToolKind::from_name(name) == ToolKind::Subagent)
                    });
                    let live_subagents = if has_subagent_step {
                        self.session_subagents(sid)
                    } else {
                        Vec::new()
                    };
                    if live_subagents.iter().any(|s| s.status == crate::slim::SubagentStatus::Running) {
                        ui.ctx().request_repaint_after(Duration::from_secs(1));
                    }
                    let idle = !self.busy(sid);
                    let last_tool = steps.iter().rposition(|m| matches!(m, Msg::Tool { .. }));
                    for (k, m) in steps.iter().enumerate().take(drawn).skip(hidden) {
                        if k >= group_end {
                            flush_nested(ui, &mut nested_guide);
                        }
                        if k < skip_to || hidden_mask[k] {
                            continue;
                        }
                        if let Some((_, grp)) = groups.iter().find(|(g, _)| *g == k) {
                            match grp {
                                SmartGroup::CodeMode { children } => {
                                    let child_slice = &steps[k + 1..k + 1 + *children];
                                    let has_action = child_slice.iter().any(|cm| {
                                        matches!(cm, Msg::Tool { name, is_error, output, .. }
                                            if *is_error || output.is_none() || matches!(ToolKind::from_name(name), ToolKind::Edit | ToolKind::Shell))
                                    });
                                    let gid = id.with(("cm-grp", k));
                                    let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(has_action);
                                    let open_anim = anim(ui, gid.with("anim"), open_g);
                                    let script_id = ui.make_persistent_id(("tool", sid, start + k));
                                    let mut script_st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), script_id, false);
                                    let (input, output, is_error, started_ms, ended_ms) = match m {
                                        Msg::Tool { input, output, is_error, started_ms, ended_ms, .. } => (input, output, *is_error, *started_ms, *ended_ms),
                                        _ => unreachable!(),
                                    };
                                    let running = output.is_none() && active;
                                    let end = if running { now } else { ended_ms };
                                    let took = step_took(started_ms, end);
                                    let sum_key = (
                                        *children,
                                        child_slice
                                            .iter()
                                            .map(|cm| match cm {
                                                Msg::Tool { name, input, .. } => {
                                                    name.len() + input.len()
                                                }
                                                _ => 0,
                                            })
                                            .sum::<usize>(),
                                    );
                                    let (target, stats) = if let Some((k_prev, t, s)) =
                                        self.codemode_summaries.get(&(sid, start + k))
                                        && *k_prev == sum_key
                                    {
                                        (t.clone(), *s)
                                    } else {
                                        let mut stats: Option<(usize, usize)> = None;
                                        let mut child_sums = Vec::with_capacity(*children);
                                        for (j, cm) in child_slice.iter().enumerate() {
                                            if let Msg::Tool { name: cn, input: ci, .. } = cm {
                                                let f = self.facts(sid, start + k + 1 + j, cn, ci);
                                                child_sums.push(f.summary.clone());
                                                if let Some((a, d)) = f.stats {
                                                    let (sa, sd) = stats.unwrap_or((0, 0));
                                                    stats = Some((sa + a, sd + d));
                                                }
                                            } else {
                                                child_sums.push(String::new());
                                            }
                                        }
                                        let target = codemode_summary(child_slice, |j, _, _| {
                                            child_sums.get(j).cloned().unwrap_or_default()
                                        });
                                        if self.codemode_summaries.len() > 256 {
                                            self.codemode_summaries.clear();
                                        }
                                        self.codemode_summaries
                                            .insert((sid, start + k), (sum_key, target.clone(), stats));
                                        (target, stats)
                                    };
                                    let recovered = is_error && step_is_recovered(steps, k, turn_recovered);
                                    let note = match output {
                                        Some(o) if !is_error => program_note(o).filter(|nt| {
                                            let t = nt.trim();
                                            !is_trivial_edit_output(t) && !t.starts_with('{') && !t.starts_with('[')
                                        }),
                                        _ => None,
                                    };
                                    let d = durs[k];
                                    let row_out = tool_row(
                                        ui,
                                        &p,
                                        StepRow {
                                            glyph: "code",
                                            verb: if running { "Executando" } else { "Programa" },
                                            target: &target,
                                            prose: true,
                                            error: is_error,
                                            recovered,
                                            running,
                                            took: &took,
                                            stats: if open_g { None } else { stats },
                                            enter: 1.0,
                                            flash: 0.0,
                                            indent: 0.0,
                                            note: note.as_deref(),
                                            share: share_of(d),
                                            slow: ruler && d == max_ms,
                                            row_h: den.tool_row_h,
                                            chevron: Some(open_anim),
                                            open_file: None,
                                        },
                                    );
                                    let row = row_out.resp;
                                    let row_rect = row.rect;
                                    guide_end = row_rect.center().y;
                                    let focused = row.has_focus();
                                    let tip = if open_g {
                                        "Clique para recolher os passos · Alt+clique para ver o script JS"
                                    } else {
                                        "Clique para ver os passos executados · Alt+clique para ver o script JS"
                                    };
                                    let clicked = row.on_hover_text(tip).clicked();
                                    let alt = ui.input(|i| i.modifiers.alt);
                                    if clicked && alt {
                                        script_st.toggle(ui);
                                    } else if clicked {
                                        ui.data_mut(|d| d.insert_temp(gid, !open_g));
                                    }
                                    if focused {
                                        let (right, left) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight), inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)));
                                        if (right && !open_g) || (left && open_g) {
                                            ui.data_mut(|d| d.insert_temp(gid, !open_g));
                                        }
                                    }
                                    script_st.show_body_unindented(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add_space(STEP_ICON_X);
                                            ui.vertical(|ui| {
                                                copied |= codemode_box(ui, &p, (Id::unique(("cm-in", sid, start + k)), Id::unique(("saida", sid, start + k))), input, codemode_result(output.as_deref(), is_error));
                                            });
                                        });
                                    });
                                    if !open_g {
                                        skip_to = k + 1 + *children;
                                        continue;
                                    }
                                    group_end = k + 1 + *children;
                                    nested_guide = Some((row_rect.left() + 6.0, row_rect.bottom() - 2.0, row_rect.bottom() - 2.0));
                                    continue;
                                }
                                SmartGroup::SameFileEdit { len, file } => {
                                    let gid = id.with(("grupo", k));
                                    let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(false);
                                    let open_anim = anim(ui, gid.with("anim"), open_g);
                                    let run = &steps[k..k + *len];
                                    let mut stats: Option<(usize, usize)> = None;
                                    for (j, rm) in run.iter().enumerate() {
                                        if let Msg::Tool { name, input, .. } = rm
                                            && let Some((a, d)) = self.facts(sid, start + k + j, name, input).stats
                                        {
                                            let (sa, sd) = stats.unwrap_or((0, 0));
                                            stats = Some((sa + a, sd + d));
                                        }
                                    }
                                    let total: u64 = durs[k..k + *len].iter().sum();
                                    let took = if total >= 1000 { fmt_ms(total) } else { String::new() };
                                    let target = format!("{file} ({len}×)");
                                    let row_out = tool_row(
                                        ui,
                                        &p,
                                        StepRow {
                                            glyph: "✏",
                                            verb: "Editou",
                                            target: &target,
                                            prose: false,
                                            error: false,
                                            recovered: false,
                                            running: false,
                                            took: &took,
                                            stats,
                                            enter: 1.0,
                                            flash: 0.0,
                                            indent: 0.0,
                                            note: None,
                                            share: share_of(total),
                                            slow: false,
                                            row_h: den.tool_row_h,
                                            chevron: Some(open_anim),
                                            open_file: Some(file.as_str()),
                                        },
                                    );
                                    let row = row_out.resp;
                                    let row_rect = row.rect;
                                    guide_end = row_rect.center().y;
                                    let focused = row.has_focus();
                                    let tip = if open_g { "Clique para juntar as edições" } else { "Clique para ver cada edição" };
                                    let mut flip = !row_out.opened_file && row.on_hover_text(tip).clicked();
                                    if focused {
                                        let (right, left) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight), inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)));
                                        flip |= (right && !open_g) || (left && open_g);
                                    }
                                    if flip {
                                        ui.data_mut(|d| d.insert_temp(gid, !open_g));
                                    }
                                    if !open_g {
                                        skip_to = k + *len;
                                        continue;
                                    }
                                    group_end = k + *len;
                                    nested_guide = Some((row_rect.left() + 6.0, row_rect.bottom() - 2.0, row_rect.bottom() - 2.0));
                                }
                                SmartGroup::Explore { len, reads, searches, analyses } => {
                                    let gid = id.with(("grupo", k));
                                    let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(false);
                                    let open_anim = anim(ui, gid.with("anim"), open_g);
                                    let run = &steps[k..k + *len];
                                    let mut lines = Vec::new();
                                    for (j, rm) in run.iter().enumerate() {
                                        if let Msg::Tool { name, input, .. } = rm {
                                            lines.push(self.facts(sid, start + k + j, name, input).summary.clone());
                                        }
                                    }
                                    let total: u64 = durs[k..k + *len].iter().sum();
                                    let took = if total >= 1000 { fmt_ms(total) } else { String::new() };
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
                                    let row_out = tool_row(
                                        ui,
                                        &p,
                                        StepRow {
                                            glyph,
                                            verb,
                                            target: &target,
                                            prose: true,
                                            error: false,
                                            recovered: false,
                                            running: false,
                                            took: &took,
                                            stats: None,
                                            enter: 1.0,
                                            flash: 0.0,
                                            indent: 0.0,
                                            note: None,
                                            share: share_of(total),
                                            slow: false,
                                            row_h: den.tool_row_h,
                                            chevron: Some(open_anim),
                                            open_file: None,
                                        },
                                    );
                                    let row = row_out.resp;
                                    let row_rect = row.rect;
                                    guide_end = row_rect.center().y;
                                    let focused = row.has_focus();
                                    let tip = if row.hovered() {
                                        format!("{}\n\n{}", lines.join("\n"), if open_g { "Clique para juntar de novo" } else { "Clique para ver cada passo" })
                                    } else {
                                        String::new()
                                    };
                                    let mut flip = row.on_hover_text(tip).clicked();
                                    if focused {
                                        let (right, left) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight), inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)));
                                        flip |= (right && !open_g) || (left && open_g);
                                    }
                                    if flip {
                                        ui.data_mut(|d| d.insert_temp(gid, !open_g));
                                    }
                                    if !open_g {
                                        skip_to = k + *len;
                                        continue;
                                    }
                                    group_end = k + *len;
                                    nested_guide = Some((row_rect.left() + 6.0, row_rect.bottom() - 2.0, row_rect.bottom() - 2.0));
                                }
                                SmartGroup::Homogeneous { len } => {
                                    let gid = id.with(("grupo", k));
                                    let open_g = ui.data(|d| d.get_temp::<bool>(gid)).unwrap_or(false);
                                    let open_anim = anim(ui, gid.with("anim"), open_g);
                                    let run = &steps[k..k + *len];
                                    let (kind, raw_name) = match &run[0] {
                                        Msg::Tool { name, .. } => (ToolKind::from_name(name), name.as_str()),
                                        _ => (ToolKind::Other, ""),
                                    };
                                    let glyph = kind.icon();
                                    let mut lines = Vec::new();
                                    let mut stats: Option<(usize, usize)> = None;
                                    for (j, rm) in run.iter().enumerate() {
                                        if let Msg::Tool { name, input, .. } = rm {
                                            let f = self.facts(sid, start + k + j, name, input);
                                            lines.push(f.summary.clone());
                                            if let Some((a, d)) = f.stats {
                                                let (sa, sd) = stats.unwrap_or((0, 0));
                                                stats = Some((sa + a, sd + d));
                                            }
                                        }
                                    }
                                    let total: u64 = durs[k..k + *len].iter().sum();
                                    let took = if total >= 1000 { fmt_ms(total) } else { String::new() };
                                    let target = kind.noun(*len);
                                    let verb = if kind == ToolKind::CodeMode {
                                        "Executou"
                                    } else {
                                        kind.verb().unwrap_or(raw_name)
                                    };
                                    let row_out = tool_row(
                                        ui,
                                        &p,
                                        StepRow {
                                            glyph,
                                            verb,
                                            target: &target,
                                            prose: true,
                                            error: false,
                                            recovered: false,
                                            running: false,
                                            took: &took,
                                            stats,
                                            enter: 1.0,
                                            flash: 0.0,
                                            indent: 0.0,
                                            note: None,
                                            share: share_of(total),
                                            slow: false,
                                            row_h: den.tool_row_h,
                                            chevron: Some(open_anim),
                                            open_file: None,
                                        },
                                    );
                                    let row = row_out.resp;
                                    let row_rect = row.rect;
                                    guide_end = row_rect.center().y;
                                    let focused = row.has_focus();
                                    let tip = if row.hovered() {
                                        format!("{}\n\n{}", lines.join("\n"), if open_g { "Clique para juntar de novo" } else { "Clique para ver cada passo" })
                                    } else {
                                        String::new()
                                    };
                                    let mut flip = row.on_hover_text(tip).clicked();
                                    if focused {
                                        let (right, left) = ui.input_mut(|inp| (inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight), inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)));
                                        flip |= (right && !open_g) || (left && open_g);
                                    }
                                    if flip {
                                        ui.data_mut(|d| d.insert_temp(gid, !open_g));
                                    }
                                    if !open_g {
                                        skip_to = k + *len;
                                        continue;
                                    }
                                    group_end = k + *len;
                                    nested_guide = Some((row_rect.left() + 6.0, row_rect.bottom() - 2.0, row_rect.bottom() - 2.0));
                                }
                            }
                        }
                        match m {
                            Msg::Tool { name, input, output, is_error, started_ms, ended_ms, .. } => {
                                let kind = ToolKind::from_name(name);
                                let glyph = kind.icon();
                                let tid = ui.make_persistent_id(("tool", sid, start + k));
                                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), tid, false);
                                let running = output.is_none() && active;
                                let end = if running { now } else { *ended_ms };
                                let took = step_took(*started_ms, end);
                                let facts = self.facts(sid, start + k, name, input);
                                let todos = &facts.todos;
                                let is_cm = kind == ToolKind::CodeMode;
                                let is_sub = kind == ToolKind::Subagent;
                                let matched_sub = if is_sub {
                                    subagents::match_tool_subagent(
                                        input,
                                        output.as_deref(),
                                        &live_subagents,
                                    )
                                } else {
                                    None
                                };
                                let sub_label = if is_sub {
                                    subagents::subagent_tool_label(name, input, running)
                                } else {
                                    None
                                };
                                let cm_label = if is_cm { codemode_script_label(input) } else { None };
                                let mut target = match (todos, &cm_label, &sub_label) {
                                    (Some(items), _, _) => format!("{} de {} feitas", items.iter().filter(|(_, s)| *s == TodoState::Done).count(), items.len()),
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
                                let since = |at: u64| if at > 0 { now.saturating_sub(at) as f32 / 1000.0 } else { f32::MAX };
                                let enter = if reduce { 1.0 } else { egui::emath::easing::cubic_out((since(*started_ms) / theme::MOTION_PAGE).min(1.0)) };
                                let flash = if reduce || running { 0.0 } else { 1.0 - (since(*ended_ms) / STEP_FLASH_S).min(1.0) };
                                if enter < 1.0 || flash > 0.0 {
                                    ui.ctx().request_repaint();
                                }
                                let note = match output {
                                    _ if is_sub => matched_sub
                                        .map(subagents::subagent_inline_note)
                                        .filter(|s| !s.is_empty()),
                                    Some(o) if !*is_error && kind == ToolKind::Search => search_hits(o).map(|n| if n == 0 { "nada encontrado".to_string() } else { plural(n, "resultado", "resultados") }),
                                    Some(o) if !*is_error && is_cm => program_note(o),
                                    _ => None,
                                };
                                let d = durs[k];
                                let recovered = *is_error && step_is_recovered(steps, k, turn_recovered);
                                let quick_open = if matches!(kind, ToolKind::Read | ToolKind::Edit) {
                                    facts.files.first().map(String::as_str)
                                } else {
                                    None
                                };
                                let row_indent = if k < group_end { 16.0 } else { 0.0 };
                                let step = StepRow {
                                    glyph,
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
                                    share: share_of(d),
                                    slow: ruler && d == max_ms,
                                    row_h: den.tool_row_h,
                                    chevron: None,
                                    open_file: quick_open,
                                };
                                let row_out = tool_row(ui, &p, step);
                                let row = row_out.resp;
                                guide_end = row.rect.center().y;
                                if let Some((_, _, ref mut gbot)) = nested_guide
                                    && k < group_end
                                {
                                    *gbot = row.rect.center().y;
                                }
                                if row.has_focus() {
                                    if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                                        st.set_open(true);
                                    }
                                    if ui.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                                        st.set_open(false);
                                    }
                                }
                                let tip = if row.hovered() && *started_ms > 0 { format!("{name} · começou {}", when_label(*started_ms, now, store::local_offset_s())) } else { name.clone() };
                                if !row_out.opened_file && row.on_hover_text(tip).clicked() {
                                    st.toggle(ui);
                                }
                                // Comando rodando: as últimas linhas num container limpo com barra lateral.
                                if running && Some(k) == last_tool && !tail.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.add_space(STEP_ICON_X + row_indent);
                                        let fr = egui::Frame::new()
                                            .fill(p.code_bg)
                                            .stroke(Stroke::new(1.0, p.border))
                                            .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
                                            .inner_margin(Margin::symmetric(8, 4))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.spacing_mut().item_spacing.y = 1.0;
                                                for line in &tail {
                                                    ui.add(egui::Label::new(RichText::new(line).font(FontId::monospace(theme::MONO_SMALL)).color(p.text3)).truncate());
                                                }
                                            })
                                            .response
                                            .rect;
                                        ui.painter().vline(fr.left() + 1.5, (fr.top() + 3.0)..=(fr.bottom() - 3.0), Stroke::new(2.0, p.border_strong));
                                    });
                                }
                                // Passo que falhou: o código de saída e a linha que explica, sem precisar abrir.
                                if *is_error
                                    && let Some((code, why)) = output.as_deref().map(|o| step_failure(name, o)).filter(|(c, w)| c.is_some() || w.is_some())
                                {
                                    ui.add_space(-ui.spacing().item_spacing.y + 1.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(STEP_TEXT_X + row_indent);
                                        ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                                        let mono = FontId::monospace(theme::MONO_SMALL);
                                        if let Some(code) = &code {
                                            ui.label(RichText::new(code).font(mono.clone()).color(if recovered { p.warning } else { p.danger }));
                                        }
                                        // Só mostra "Pedir para corrigir" na linha principal se a falha NÃO foi recuperada.
                                        let fix = idle && !recovered;
                                        if let Some(why) = &why {
                                            ui.scope(|ui| {
                                                if fix {
                                                    ui.set_max_width((ui.available_width() - 130.0).max(40.0));
                                                }
                                                ui.add(egui::Label::new(RichText::new(why).font(mono).color(if recovered { p.text3 } else { p.text2 })).truncate());
                                            });
                                        }
                                        if fix {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.add_space(theme::SPACE_S);
                                                if text_link(ui, "Pedir para corrigir", theme::FS_SMALL, &p).on_hover_text("Manda a saída do erro ao agente e pede a correção").clicked() {
                                                    let ask = fix_request_text(&target, output.as_deref().unwrap_or(""));
                                                    ui.data_mut(|d| d.insert_temp(fix_request_id(), ask));
                                                }
                                            });
                                        }
                                    });
                                }
                                st.show_body_unindented(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add_space(STEP_ICON_X + row_indent);
                                        ui.vertical(|ui| {
                                            if let Some(items) = todos {
                                                todo_list(ui, &p, items);
                                            } else if let Some(lines) = facts.diff.get_or_init(|| edit_diff(name, input)).as_deref() {
                                                let file_ref = facts.files.first().map(String::as_str);
                                                let scope = format!("step:{sid}:{}", start + k);
                                                if inline_diff(ui, &p, Id::unique(("diff-passo", sid, start + k)), lines, file_ref, facts.stats, Some((&mut self.review, sid, scope.as_str())))
                                                    && let Some(f) = facts.files.first()
                                                {
                                                    open_diff = Some(f.clone());
                                                }
                                                if let Some(o) = output
                                                    && !o.trim().is_empty()
                                                    && (*is_error || !is_trivial_edit_output(o))
                                                {
                                                    ui.add_space(theme::SPACE_XS);
                                                    let lbl = if *is_error { "Erro" } else { "Saída" };
                                                    let (c, _) = tool_output_box(ui, &p, Id::unique(("saida", sid, start + k)), OutputSpec { label: Some(lbl), text: o, lang: None, copy_text: o, action: None });
                                                    if c {
                                                        copied = true;
                                                    }
                                                }
                                            } else if kind == ToolKind::Shell
                                                && let Some((cmd, cwd)) = shell_input_parts(input)
                                            {
                                                let out_clean = output.as_deref().map(str::trim_end).filter(|o| !o.is_empty());
                                                let body = match out_clean {
                                                    Some(o) => format!("$ {cmd}\n{o}"),
                                                    None => format!("$ {cmd}"),
                                                };
                                                let lbl = match &cwd {
                                                    Some(d) => format!("Terminal · {d}"),
                                                    None => "Terminal".to_string(),
                                                };
                                                let copy_src = out_clean.unwrap_or(&cmd);
                                                let (c, act) = tool_output_box(ui, &p, Id::unique(("saida", sid, start + k)), OutputSpec { label: Some(&lbl), text: &body, lang: None, copy_text: copy_src, action: Some((">_", "Terminal")) });
                                                if c {
                                                    copied = true;
                                                }
                                                if act {
                                                    ui.data_mut(|d| d.insert_temp(terminal_request_id(), cmd));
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
                                                    let (c, act) = tool_output_box(
                                                        ui,
                                                        &p,
                                                        Id::unique(("saida", sid, start + k)),
                                                        OutputSpec {
                                                            label: Some(&lbl),
                                                            text: o,
                                                            lang: (!lang.is_empty()).then_some(lang),
                                                            copy_text: o,
                                                            action: Some(("↗", "Abrir")),
                                                        },
                                                    );
                                                    if c {
                                                        copied = true;
                                                    }
                                                    if act {
                                                        ui.data_mut(|d| d.insert_temp(file_request_id(), path));
                                                    }
                                                } else {
                                                    tool_input_view(ui, input, &p);
                                                }
                                            } else if is_cm {
                                                copied |= codemode_box(ui, &p, (Id::unique(("cm-in", sid, start + k)), Id::unique(("saida", sid, start + k))), input, codemode_result(output.as_deref(), *is_error));
                                            } else if is_sub {
                                                self.inline_subagent_step_body(
                                                    ui,
                                                    sid,
                                                    Id::unique(("sub-inline", sid, start + k)),
                                                    matched_sub,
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
                                                    let lbl = if *is_error { "Erro" } else { "Saída" };
                                                    let (c, _) = tool_output_box(ui, &p, Id::unique(("saida", sid, start + k)), OutputSpec { label: Some(lbl), text: o, lang: None, copy_text: o, action: None });
                                                    if c {
                                                        copied = true;
                                                    }
                                                }
                                            }
                                            if *is_error && recovered && idle {
                                                ui.add_space(theme::SPACE_XXS);
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if text_link(ui, "Pedir para corrigir", theme::FS_SMALL, &p).clicked() {
                                                        let ask = fix_request_text(&target, output.as_deref().unwrap_or(""));
                                                        ui.data_mut(|d| d.insert_temp(fix_request_id(), ask));
                                                    }
                                                });
                                            }
                                        });
                                    });
                                });
                            }
                            Msg::Thinking { text, at_ms } => {
                                let streaming_now = active && k + 1 == steps.len();
                                let next = steps.get(k + 1).and_then(|m| match m {
                                    Msg::Tool { started_ms, .. } if *started_ms > 0 => Some(*started_ms),
                                    Msg::Thinking { at_ms, .. } if *at_ms > 0 => Some(*at_ms),
                                    _ => None,
                                });
                                let (live_t, took) = match next {
                                    Some(b) => (false, step_took(*at_ms, b)),
                                    None if streaming_now => (true, step_took(*at_ms, now)),
                                    None => (false, String::new()),
                                };
                                let more_id = ui.make_persistent_id(("pensou", sid, start + k));
                                let open: bool = ui.data(|d| d.get_temp(more_id)).unwrap_or(false);
                                // Terminado e fechado: uma linha de passo ("Pensou", com o tempo na coluna dos
                                // tempos); o clique abre o texto inteiro.
                                if !streaming_now && !open {
                                    let row = tool_row(ui, &p, StepRow { glyph: "spark", verb: "Pensou", took: &took, row_h: den.tool_row_h, ..StepRow::PLAIN }).resp;
                                    guide_end = row.rect.center().y;
                                    if row.on_hover_text("Mostrar o raciocínio").clicked() {
                                        ui.data_mut(|d| d.insert_temp(more_id, true));
                                    }
                                    continue;
                                }
                                let cap = FontId::proportional(theme::FS_CAPTION);
                                let took_w = match (took.is_empty(), live_t) {
                                    (true, _) => 0.0,
                                    (false, true) => tabular_width(ui.painter(), &took, &cap),
                                    (false, false) => ui.painter().layout_no_wrap(took.clone(), cap.clone(), Color32::PLACEHOLDER).size().x,
                                };
                                let right = ui.cursor().left() + ui.available_width();
                                ui.add_space(theme::SPACE_XS);
                                let mut first_row = 0.0;
                                ui.horizontal(|ui| {
                                    ui.add_space(theme::SPACE_L);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        let (preview, truncated) = if streaming_now && !open {
                                            thinking_tail(text, 240)
                                        } else {
                                            (text.trim().to_owned(), false)
                                        };
                                        let wrap_w = (ui.available_width()
                                            - if took_w > 0.0 { took_w + 20.0 } else { 10.0 })
                                        .max(80.0);
                                        // Ainda chegando: só o fim do texto; expandido ou concluído, formata em Markdown.
                                        if open || !truncated {
                                            let think_pal = Palette { ink: p.text2, ..p };
                                            let think_md = MdStyle::of(
                                                &den,
                                                theme::FS_SMALL,
                                                theme::PROSE_LINE,
                                            );
                                            let r = egui::Frame::NONE
                                                .inner_margin(Margin {
                                                    left: 10,
                                                    right: 0,
                                                    top: 1,
                                                    bottom: 1,
                                                })
                                                .show(ui, |ui| {
                                                    ui.set_width((wrap_w - 10.0).max(60.0));
                                                    type ThinkMdCache =
                                                        HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>;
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
                                                            ui,
                                                            &preview,
                                                            &think_pal,
                                                            &mut map,
                                                            think_md,
                                                        );
                                                    });
                                                })
                                                .response
                                                .rect;
                                            ui.painter().rect_filled(
                                                egui::Rect::from_min_max(
                                                    egui::pos2(r.left() + 1.0, r.top() + 2.0),
                                                    egui::pos2(r.left() + 3.0, r.bottom() - 2.0),
                                                ),
                                                CornerRadius::same(theme::RADIUS_XXS),
                                                p.border_strong.gamma_multiply(0.75),
                                            );
                                            first_row = r.top() + (theme::FS_SMALL * theme::PROSE_LINE) * 0.5;
                                        } else {
                                            let mut fmt = egui::TextFormat::simple(
                                                FontId::proportional(theme::FS_SMALL),
                                                p.text3,
                                            );
                                            fmt.line_height =
                                                Some(theme::FS_SMALL * theme::PROSE_LINE);
                                            let mut job =
                                                egui::text::LayoutJob::single_section(preview, fmt);
                                            job.wrap.max_width = wrap_w;
                                            let galley = ui.painter().layout_job(job);
                                            let row_h = galley
                                                .rows
                                                .first()
                                                .map_or(galley.size().y, |r| r.rect().height());
                                            let slot = ui.painter().add(egui::Shape::Noop);
                                            let resp = ui.add(egui::Label::new(galley).selectable(false).sense(Sense::click()));
                                            first_row = resp.rect.top() + row_h / 2.0;
                                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Mostrar o raciocínio inteiro"));
                                            let h = anim(ui, resp.id.with("hover"), resp.hovered());
                                            if h > 0.0 {
                                                ui.painter().set(slot, egui::Shape::rect_filled(resp.rect.expand2(Vec2::new(6.0, 3.0)), CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(h)));
                                            }
                                            focus_ring(ui, &resp, resp.rect.expand2(Vec2::new(6.0, 3.0)), theme::RADIUS_S, &p);
                                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Mostrar o raciocínio inteiro").clicked() {
                                                ui.data_mut(|d| d.insert_temp(more_id, true));
                                            }
                                        }
                                        if open && text_link(ui, "Mostrar menos", theme::FS_CAPTION, &p).clicked() {
                                            ui.data_mut(|d| d.insert_temp(more_id, false));
                                        }
                                    });
                                });
                                if took_w > 0.0 {
                                    let pos = egui::pos2(right - 10.0 - took_w, first_row);
                                    if live_t {
                                        paint_tabular(ui.painter(), pos, &took, &cap, p.text3);
                                    } else {
                                        ui.painter().text(pos, egui::Align2::LEFT_CENTER, &took, cap, p.text3.gamma_multiply(0.8));
                                    }
                                }
                                guide_end = first_row;
                                ui.add_space(theme::SPACE_XS);
                            }
                            _ => {}
                        }
                    }
                    flush_nested(ui, &mut nested_guide);
                    let thinking_now = matches!(steps.last(), Some(Msg::Thinking { .. })) && live_phase.as_deref().is_none_or(|ph| ph.starts_with("Pensando"));
                    if active && !thinking_now && steps.last().is_none_or(|m| !matches!(m, Msg::Tool { output: None, .. })) {
                        let r = ui.horizontal(|ui| {
                            ui.add_space(theme::SPACE_L);
                            let idle = if let Some(phase) = &live_phase {
                                phase.clone()
                            } else if !steps.is_empty() {
                                "Pensando…".to_string()
                            } else if waiting_on.is_empty() {
                                "Esperando o agente…".to_string()
                            } else {
                                format!("Esperando a resposta de {waiting_on}…")
                            };
                            shimmer(ui, &idle, theme::FS_UI, &p, reduce);
                        });
                        guide_end = r.response.rect.center().y;
                    }
                    ui.add_space(theme::SPACE_XS);
                });
                let x = ui.min_rect().left() + 7.0;
                // A linha-guia cresce até o passo novo em vez de saltar.
                let end = top + ease_to(ui.ctx(), id.with("guia"), guide_end - top, theme::MOTION_MOVE);
                if end > top {
                    ui.painter().vline(x, top..=end, Stroke::new(1.0, p.border.lerp_to_gamma(p.border_strong, 0.6)));
                }
            });
        });
        let body_bottom = ui.cursor().top();
        if timeline_polish::paint_sticky_work_header(
            ui,
            &p,
            ui.clip_rect(),
            header.response.rect,
            body_bottom,
            ui.max_rect().x_range(),
            &title,
            fail_label.as_deref(),
            fail_color,
            active,
            open_f,
            id.with("sticky"),
        ) {
            state.set_open(false);
            state.store(ui.ctx());
            self.user_toggled_work.insert(key);
        }
        let after = if state.is_open() {
            den.after_work_open
        } else {
            den.after_work_closed
        };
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
            let Msg::Tool {
                name,
                input,
                is_error,
                ..
            } = m
            else {
                continue;
            };
            if !*is_error && is_edit_tool(name) {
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

    /// O estado do git de cada arquivo de um cartão de mudanças, quando já se sabe: o git é lido
    /// fora da tela (a cada 4 s), o mesmo que marca a árvore do painel.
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
        self.switch_ws_project(proj.id);
        // O git fala em caminhos relativos à pasta do projeto (ou worktree da sessão).
        let rel = Path::new(file)
            .strip_prefix(&ws_dir)
            .or_else(|_| Path::new(file).strip_prefix(&proj.path))
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| file.trim_start_matches("./").to_string());
        self.store.settings.show_workspace = true;
        self.ws.tab = Some(WsTab::Changes);
        self.ws.changes.at = None;
        self.ws.diff.staged = staged;
        self.ws.diff.diff = Ok(workspace::Diff::default());
        self.ws.diff.file = Some(rel.clone());
        self.load_diff(ctx, &proj, rel, staged);
        self.mark_dirty();
    }

    // ---------- painel do projeto ----------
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
#[derive(Debug, PartialEq)]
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

/// Quantos arquivos o cartão de mudanças lista antes do "e mais N".
pub(in crate::app) const CARD_FILES: usize = 5;
/// Altura do cabeçalho e de cada linha do cartão de mudanças.
pub(in crate::app) const CARD_ROW_H: f32 = 24.0;
/// Quantos turnos do fim da conversa ficam sempre abertos; os anteriores recolhem para uma linha.
pub(in crate::app) const TURNS_OPEN: usize = 3;

/// O que um turno recolhido conta de si: quantos passos e quantos arquivos editados.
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

/// Um turno antigo recolhido: o pedido numa linha e, à direita, o que o turno fez. O clique abre.
pub(in crate::app) fn folded_turn(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    ask: &str,
    steps: u16,
    files: u16,
) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), theme::ROW_H),
        Sense::hover(),
    );
    let resp = ui.interact(r, id, Sense::click());
    let ask = ask.lines().next().unwrap_or("");
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            false,
            format!("Turno recolhido: {ask}"),
        )
    });
    if ui.is_rect_visible(r) {
        let h = anim(ui, id.with("hover"), resp.hovered());
        if h > 0.0 {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(theme::ROW_RADIUS),
                p.hover.gamma_multiply(h),
            );
        }
        paint_chevron(
            ui.painter(),
            egui::pos2(r.left() + theme::SPACE_L, r.center().y),
            0.0,
            p.text3.lerp_to_gamma(p.ink, h),
        );
        let meta = match (steps, files) {
            (0, _) => "só resposta".to_string(),
            (s, 0) => plural(usize::from(s), "passo", "passos"),
            (s, f) => format!(
                "{} · {}",
                plural(usize::from(s), "passo", "passos"),
                plural(usize::from(f), "arquivo", "arquivos")
            ),
        };
        let right = ui.painter().text(
            egui::pos2(r.right() - theme::SPACE_M, r.center().y),
            egui::Align2::RIGHT_CENTER,
            meta,
            FontId::proportional(theme::FS_SMALL),
            p.text3,
        );
        let text_x = r.left() + theme::SPACE_XXL;
        paint_elided(
            ui.painter(),
            egui::pos2(text_x, r.center().y),
            ask,
            FontId::proportional(theme::FS_UI),
            p.text2.lerp_to_gamma(p.ink, h),
            right.left() - text_x - theme::SPACE_L,
        );
        focus_ring(ui, &resp, r, theme::ROW_RADIUS, p);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Abrir o turno")
}

/// Onde começa o texto de uma linha do cartão (depois da letra do git); o "e mais" alinha aqui.
pub(in crate::app) const CARD_TEXT_X: f32 = 32.0;
/// Raio das linhas do cartão: o do cartão menos a margem dele (peça dentro de peça).
pub(in crate::app) const CARD_ROW_RADIUS: u8 = theme::BLOCK_RADIUS - theme::SPACE_XS as u8;

pub(in crate::app) enum CardPick {
    File(String),
    All,
    /// O "Concluído" do cabeçalho: abre (ou fecha) os passos do turno.
    Lead,
    /// Pede revisão em modo somente leitura deste turno.
    Review,
}

/// O fim do turno no cabeçalho do cartão, antes da contagem de arquivos.
pub(in crate::app) struct CardLead<'a> {
    pub(in crate::app) text: &'a str,
    pub(in crate::app) color: Color32,
    pub(in crate::app) tip: &'a str,
    /// Clicar abre os passos do turno.
    pub(in crate::app) toggles: bool,
}

/// Cartão no fim do turno com os arquivos que ele mudou: cada linha abre o diff do arquivo no
/// painel; "Ver todas" abre a aba Mudanças. `foot` desenha o pé do cartão, na mesma moldura.
/// Devolve também o trecho livre do cabeçalho (antes de "Ver todas"), onde entram as ações da resposta.
/// `marks` traz o estado do git de cada arquivo (na mesma ordem), quando já se sabe.
pub(in crate::app) fn changes_card(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    files: &[TurnFile],
    marks: &[Option<GitMark>],
    lead: Option<CardLead>,
    foot: impl FnOnce(&mut Ui),
) -> (Option<CardPick>, egui::Rect) {
    let mut pick = None;
    let mut free = egui::Rect::NOTHING;
    // Cartão plano, como o bloco de código ao lado dele: borda e o fundo da página um tom abaixo.
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .inner_margin(Margin::same(theme::SPACE_XS as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let font = FontId::proportional(theme::FS_SMALL);
            // Cabeçalho: quantos arquivos, o total de linhas (quando se sabe) e "Ver todas".
            let (head, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), CARD_ROW_H), Sense::hover());
            let title = plural(files.len(), "arquivo alterado", "arquivos alterados");
            let mut x = head.left() + 10.0;
            if let Some(lead) = &lead {
                let g = ui
                    .painter()
                    .layout_no_wrap(lead.text.to_owned(), font.clone(), lead.color);
                let lr = egui::Rect::from_min_size(
                    egui::pos2(x, head.center().y - g.size().y / 2.0),
                    g.size(),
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
                ui.painter().galley(lr.min, g, lead.color);
                if lead.toggles {
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("{}: mostrar os passos", lead.text),
                        )
                    });
                    if resp.hovered() {
                        ui.painter().hline(
                            lr.x_range(),
                            lr.bottom() - 1.0,
                            Stroke::new(1.0, lead.color),
                        );
                    }
                    focus_ring(ui, &resp, lr.expand(2.0), theme::RADIUS_XS, p);
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(lead.tip)
                        .clicked()
                    {
                        pick = Some(CardPick::Lead);
                    }
                } else if !lead.tip.is_empty() {
                    resp.on_hover_text(lead.tip);
                }
                let dot = ui.painter().text(
                    egui::pos2(lr.right() + 6.0, head.center().y),
                    egui::Align2::LEFT_CENTER,
                    "·",
                    font.clone(),
                    p.text3,
                );
                x = dot.right() + 6.0;
            }
            let t = ui.painter().text(
                egui::pos2(x, head.center().y),
                egui::Align2::LEFT_CENTER,
                &title,
                theme::medium(theme::FS_SMALL),
                p.text2,
            );
            // Onde termina o que o cabeçalho mostra à esquerda (o resto é livre para quem chama).
            let mut used = t.right();
            if files.iter().all(|f| f.counted) {
                // O total em números só com mais de um arquivo (com um, a linha dele já diz); a
                // minibarra mostra de relance quanto foi acrescentado e quanto foi tirado.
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
                let bar = paint_diffstat(ui.painter(), egui::pos2(sx, head.center().y), a, d, p);
                used = bar.right();
                ui.interact(bar, id.with("minibarra"), Sense::hover())
                    .on_hover_text(format!("+{a} −{d} linhas"));
            }
            let mut link = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(head.shrink2(Vec2::new(6.0, 0.0)))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            link.spacing_mut().item_spacing.x = 8.0;
            let all = text_link(&mut link, "Ver todas", theme::FS_SMALL, p);
            let rev = text_link(&mut link, "Revisar", theme::FS_SMALL, p);
            let free_right = rev.rect.left() - 6.0;
            free = egui::Rect::from_min_max(
                egui::pos2((used + ACTIONS_GAP).min(free_right), head.min.y),
                egui::pos2(free_right, head.max.y),
            );
            if all
                .on_hover_text("Abre a aba Mudanças do painel do projeto")
                .clicked()
            {
                pick = Some(CardPick::All);
            }
            if rev
                .on_hover_text("Revisar alterações deste turno em modo somente leitura")
                .clicked()
            {
                pick = Some(CardPick::Review);
            }
            for (k, f) in files.iter().take(CARD_FILES).enumerate() {
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), CARD_ROW_H),
                    Sense::click(),
                );
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Ver o diff de {}", f.path),
                    )
                });
                let h = anim(ui, id.with(("arquivo", k)), resp.hovered());
                let fill = if resp.is_pointer_button_down_on() {
                    p.border
                } else {
                    p.hover.gamma_multiply(h)
                };
                if fill.a() > 0 {
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(CARD_ROW_RADIUS), fill);
                }
                // A letra do git (como na árvore do painel) quando já se sabe; antes disso, o ícone.
                let mark = marks.get(k).copied().flatten();
                match mark {
                    Some((letter, color, _)) => {
                        ui.painter().text(
                            r.left_center() + Vec2::new(17.0, 0.0),
                            egui::Align2::CENTER_CENTER,
                            letter,
                            FontId::monospace(theme::MONO),
                            color,
                        );
                    }
                    None => paint_icon(
                        ui.painter(),
                        r.left_center() + Vec2::new(17.0, 0.0),
                        "📄",
                        13.0,
                        p.text3.lerp_to_gamma(p.text2, h),
                    ),
                }
                // As linhas à direita; o caminho corta no meio para manter o nome do arquivo.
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
                ui.painter().text(
                    r.left_center() + Vec2::new(CARD_TEXT_X, 0.0),
                    egui::Align2::LEFT_CENTER,
                    shown,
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
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tip)
                    .clicked()
                {
                    pick = Some(CardPick::File(f.path.clone()));
                }
            }
            if files.len() > CARD_FILES {
                ui.horizontal(|ui| {
                    ui.set_height(CARD_ROW_H);
                    ui.add_space(CARD_TEXT_X);
                    if text_link(
                        ui,
                        &format!(
                            "e mais {}",
                            plural(files.len() - CARD_FILES, "arquivo", "arquivos")
                        ),
                        theme::FS_SMALL,
                        p,
                    )
                    .clicked()
                    {
                        pick = Some(CardPick::All);
                    }
                });
            }
            // O pé do cartão (a revisão do turno, quando existe) entra na mesma moldura.
            foot(ui);
        });
    (pick, free)
}

/// Quantos dos 5 quadradinhos da minibarra ficam verdes e quantos vermelhos (os dois lados
/// aparecem sempre que houver linha daquele lado). Sem linha nenhuma, nenhum se acende.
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
        painter.rect_filled(r, CornerRadius::same(theme::RADIUS_XXS), c);
    }
    egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - SIDE / 2.0),
        Vec2::new(DIFFSTAT_BLOCKS as f32 * (SIDE + GAP) - GAP, SIDE),
    )
}

/// Letra, cor e nome de um estado do git (ver `change_mark`).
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
    let a = painter.text(
        left_center,
        egui::Align2::LEFT_CENTER,
        format!("+{added}"),
        font.clone(),
        p.success,
    );
    let d = painter.text(
        egui::pos2(a.right() + 4.0, left_center.y),
        egui::Align2::LEFT_CENTER,
        format!("−{removed}"),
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
    let w = |t: String| {
        painter
            .layout_no_wrap(t, font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };
    w(format!("+{added}")) + 4.0 + w(format!("−{removed}"))
}

/// Pausa entre duas mensagens suas que ganha a hora no meio da conversa (no mesmo dia).
pub(in crate::app) const TURN_BREAK_MS: u64 = 30 * 60 * 1000;

/// A mensagem de `at` chegou depois de uma pausa longa desde a anterior (`prev`).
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
        // Só o número logo depois de "US$" (vírgula decimal), sem o que vier depois dele.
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

/// Tokens somados da sessão, lidos das linhas "Concluído: 12.345 tokens de entrada, 678 de saída"
/// que o Codex deixa ao fim de cada turno.
pub(in crate::app) fn session_tokens(msgs: &[Msg]) -> u64 {
    // O número (com ponto de milhar) logo antes de `tail`.
    pub(in crate::app) fn before(text: &str, tail: &str) -> u64 {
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

/// Texto do cabeçalho à direita do título: o que a sessão já gastou (tokens e, nas conversas
/// dos CLIs antigos, o custo em US$); vazio antes do primeiro gasto.
#[cfg(test)]
pub(in crate::app) fn header_info(msgs: &[Msg]) -> String {
    spend_label(session_tokens(msgs), session_cost(msgs))
}

/// A partir de quanto da janela de contexto (%) o anel aparece no cabeçalho, e a largura dele.
pub(in crate::app) const CTX_RING_FROM: u64 = 50;
pub(in crate::app) const CTX_RING_W: f32 = 42.0;

/// Quanto da janela de contexto está em uso, em % inteiro.
pub(in crate::app) fn context_pct(used: u64, window: u64) -> u32 {
    ((used as f64 / window as f64) * 100.0)
        .clamp(0.0, 999.0)
        .round() as u32
}

/// O gasto da sessão para o menu "⋯": tokens e custo, o que houver.
pub(in crate::app) fn spend_label(tokens: u64, cost: f64) -> String {
    let parts = [
        (tokens > 0).then(|| fmt_tokens(tokens)),
        (cost > 0.0).then(|| format!("US$ {}", agent::decimal_br(cost, 2))),
    ];
    parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ")
}

/// Diff de um passo de edição, montado da entrada: Edit (antes e depois), MultiEdit, Write (o
/// arquivo todo, como acrescentado) e patches. None quando não é edição ou não há linhas.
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
    }
}

/// Linhas de contexto mantidas em volta da mudança de um Edit.
pub(in crate::app) const EDIT_CONTEXT: usize = 2;

/// Antes e depois de um Edit: o começo e o fim iguais viram contexto (até `EDIT_CONTEXT`
/// linhas), o meio sai como tirado e acrescentado.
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

/// Diff curto dentro da conversa: borda limpa, cabeçalho discreto com arquivo e ação de abrir no
/// painel, realce de sintaxe por extensão e altura natural sem colapsar dentro do `ScrollArea` pai.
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
    use workspace::DiffKind;
    const ROW_H: f32 = 19.0;
    const MAX_H: f32 = 260.0;
    let font = FontId::monospace(theme::MONO_SMALL);
    let lang = file.map(|f| path_lang(Path::new(f))).unwrap_or("");
    let mut open_panel = false;
    let has_widgets = match (&review, file) {
        (Some((rev, sid, scope)), Some(f)) => rev.has_inline_widgets(*sid, scope, f),
        _ => false,
    };
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(f) = file {
                let (bar, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
                ui.painter().hline(
                    bar.x_range(),
                    bar.bottom() - 0.5,
                    Stroke::new(1.0, p.border),
                );
                let cap = FontId::proportional(theme::FS_CAPTION);
                let mono = FontId::monospace(theme::MONO_SMALL);
                let right_w = 32.0;
                let max_name = (bar.width() - right_w - 84.0).max(60.0);
                let shown = fit_middle(ui.painter(), f, &mono, max_name);
                let fr = paint_elided(
                    ui.painter(),
                    bar.left_center() + Vec2::new(10.0, 0.0),
                    &shown,
                    mono,
                    p.text2,
                    max_name,
                );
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
                let mut slot = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(bar.shrink2(Vec2::new(6.0, 0.0)))
                        .layout(Layout::right_to_left(Align::Center)),
                );
                if bar_icon(&mut slot, "↗", "Ver no painel", p).clicked() {
                    open_panel = true;
                }
            }
            let anchored_lines: HashSet<usize> = if has_widgets
                && let (Some((rev, sid, scope)), Some(f)) = (review.as_mut(), file)
            {
                let rctx = review::DiffReviewCtx {
                    sid: *sid,
                    scope,
                    file: f,
                    lines,
                };
                rev.refresh_anchors(&rctx)
            } else {
                HashSet::new()
            };
            let paint_lines = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(theme::SPACE_XS);
                let width = ui.available_width();
                let clip = ui.clip_rect().expand(ROW_H * 2.0);
                for (idx, l) in lines.iter().enumerate() {
                    let row_top = ui.cursor().top();
                    if (!has_widgets || !anchored_lines.contains(&idx))
                        && (row_top > clip.bottom() || row_top + ROW_H < clip.top())
                    {
                        ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
                        continue;
                    }
                    let (bg, mark, ink) = match l.kind {
                        DiffKind::Add => (p.success.gamma_multiply(0.12), "+", p.ink),
                        DiffKind::Del => (p.danger.gamma_multiply(0.12), "−", p.ink),
                        DiffKind::Hunk => (Color32::TRANSPARENT, "", p.text3),
                        DiffKind::Same => (Color32::TRANSPARENT, "", p.text2),
                    };
                    let job =
                        review::diff_line_job(l, lang, p, theme::MONO_SMALL, ink, f32::INFINITY);
                    let galley = ui.painter().layout_job(job);
                    let (r, row_resp) = ui.allocate_exact_size(
                        Vec2::new(width.max(32.0 + galley.size().x + 12.0), ROW_H),
                        Sense::hover(),
                    );
                    if bg.a() > 0 {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
                    }
                    if let (Some((rev, sid, scope)), Some(f)) = (review.as_mut(), file) {
                        let rctx = review::DiffReviewCtx {
                            sid: *sid,
                            scope,
                            file: f,
                            lines,
                        };
                        if rev.is_line_selected(&rctx, idx) {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::ZERO,
                                p.info.gamma_multiply(0.14),
                            );
                        }
                    }
                    let mark_c = if l.kind == DiffKind::Add {
                        p.success
                    } else {
                        p.danger
                    };
                    ui.painter().text(
                        egui::pos2(r.left() + 20.0, r.center().y),
                        egui::Align2::CENTER_CENTER,
                        mark,
                        font.clone(),
                        mark_c,
                    );
                    ui.painter().galley(
                        egui::pos2(r.left() + 32.0, r.center().y - galley.size().y / 2.0),
                        galley,
                        ink,
                    );
                    if let (Some((rev, sid, scope)), Some(f)) = (review.as_mut(), file) {
                        let rctx = review::DiffReviewCtx {
                            sid: *sid,
                            scope,
                            file: f,
                            lines,
                        };
                        rev.paint_gutter_plus(ui, p, &rctx, idx, r, row_resp.hovered());
                        rev.show_after_line(ui, p, &rctx, idx, width);
                    }
                }
                ui.add_space(theme::SPACE_XS);
            };
            let natural_h = lines.len() as f32 * ROW_H + 8.0;
            if natural_h <= MAX_H {
                // Sem `ScrollArea` vertical quando o diff cabe inteiro: evita o colapso para 64 px no egui.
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
    // Saída curta e sem ação própria: só o texto, com o copiar flutuando no canto.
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

/// Até quantas linhas a saída de uma ferramenta fica sem barra.
pub(in crate::app) const OUTPUT_BARE_LINES: usize = 3;

/// Programa e retorno do Code Mode numa caixa só, com um fio entre os dois. `result` traz o
/// rótulo ("Retorno" ou "Erro"), o texto mostrado e o que o copiar leva. Diz se algo foi copiado.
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
/// Devolve onde o bloco ficou.
pub(in crate::app) fn block_frame(
    ui: &mut Ui,
    p: &Palette,
    add: impl FnOnce(&mut Ui),
) -> egui::Rect {
    egui::Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::BLOCK_RADIUS))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        })
        .response
        .rect
}

/// Botões de um bloco sem barra: flutuam no canto de cima, à direita, enquanto o mouse está no
/// bloco ou o teclado num deles (existem sempre, para o teclado chegar). `add` os desenha da
/// direita para a esquerda; `fill` é o fundo do bloco, que cobre o texto atrás deles.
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
    let mut slot = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip)
            .layout(Layout::right_to_left(Align::Center)),
    );
    slot.multiply_opacity(t);
    slot.spacing_mut().item_spacing.x = theme::SPACE_XXS;
    add(&mut slot);
    if t > 0.0 {
        ui.painter().set(
            back,
            egui::Shape::rect_filled(
                slot.min_rect(),
                CornerRadius::same(theme::RADIUS_S),
                fill.gamma_multiply(t),
            ),
        );
    }
}

/// Uma seção de saída: a barra (rótulo e botões), quando `label` vem, e o texto. A moldura é de
/// quem chama. Devolve se copiou e se a ação própria (`action`) foi pedida.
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
    let mut copied = false;
    let mut acted = false;
    let wrap_id = id.with("wrap");
    let mut wrap = ui.data(|d| d.get_temp::<bool>(wrap_id)).unwrap_or(false);
    let total_lines = text.lines().count().max(1);
    if let Some(label) = label {
        let title = if total_lines > 1 {
            format!("{label} · {total_lines} linhas")
        } else {
            label.to_string()
        };
        let (bar, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_BAR_H), Sense::hover());
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, p.border),
        );
        ui.painter().text(
            bar.left_center() + Vec2::new(BLOCK_PAD, 0.0),
            egui::Align2::LEFT_CENTER,
            &title,
            FontId::proportional(theme::FS_CAPTION),
            p.text3,
        );
        let mut slot = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(Vec2::new(theme::SPACE_XS, 0.0)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        slot.spacing_mut().item_spacing.x = theme::SPACE_XXS;
        if bar_icon(&mut slot, "⧉", "Copiar", p).clicked() {
            ui.ctx().copy_text(copy_text.to_owned());
            copied = true;
        }
        let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        let cell = cached_mono_cell(
            slot.painter(),
            FontId::monospace(theme::MONO_SMALL),
            ui.ctx().pixels_per_point().to_bits(),
            ui.ctx().zoom_factor().to_bits(),
        );
        if (wrap || longest as f32 * cell + 24.0 > bar.width())
            && bar_icon(
                &mut slot,
                "☰",
                if wrap {
                    "Rolar linhas longas de lado"
                } else {
                    "Quebrar linhas longas"
                },
                p,
            )
            .clicked()
        {
            wrap = !wrap;
            ui.data_mut(|d| d.insert_temp(wrap_id, wrap));
        }
        if let Some((glyph, act_label)) = action
            && bar_icon(&mut slot, glyph, act_label, p).clicked()
        {
            acted = true;
        }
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

/// Saída trivial de edição ("ok", "patched ...") que só gera ruído visual abaixo do diff.
pub(in crate::app) fn is_trivial_edit_output(output: &str) -> bool {
    let t = output.trim();
    if t.is_empty() || t.lines().count() > 2 {
        return false;
    }
    let low = t.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "ok" | "done" | "applied" | "updated" | "success" | "null"
    ) || low.starts_with("patched ")
        || low.starts_with("edited ")
        || low.starts_with("wrote ")
        || low.starts_with("successfully ")
}

/// O retorno de uma célula do Code Mode como a caixa mostra: rótulo, texto (a falha sem o
/// recado interno) e o texto cru, que o copiar leva. `None` enquanto roda ou sem retorno.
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

/// Remove o recado interno ao modelo no topo de falhas do `codemode` para mostrar direto a causa real.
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
    let cmd = v
        .get("command")
        .or_else(|| v.get("cmd"))
        .and_then(|x| x.as_str())?
        .trim()
        .to_string();
    if cmd.is_empty() {
        return None;
    }
    let cwd = v
        .get("cwd")
        .or_else(|| v.get("workdir"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some((cmd, cwd))
}

/// Extrai caminho (e faixa de linhas opcional) de uma chamada de leitura de arquivo.
pub(in crate::app) fn read_input_parts(input: &str) -> Option<(String, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let path = v
        .get("file_path")
        .or_else(|| v.get("path"))
        .and_then(|x| x.as_str())?
        .trim()
        .to_string();
    if path.is_empty() {
        return None;
    }
    let start = v
        .get("offset")
        .or_else(|| v.get("start_line"))
        .or_else(|| v.get("line"))
        .and_then(|x| x.as_u64());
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
