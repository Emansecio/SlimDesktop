use super::*;

fn session() -> store::Session {
    let mut st = Store::default();
    let p = st.add_project("A", "/tmp".into(), AgentKind::Slim, Autonomy::Edit);
    let id = st.add_session(p);
    st.session(id).unwrap().clone()
}

#[test]
fn tool_end_fills_matching_tool_and_exit_closes_open_ones() {
    let mut s = session();
    let mut fin = false;
    s.messages.push(Msg::User {
        text: "x".into(),
        at_ms: 0,
        model: String::new(),
    });
    apply_event(
        &mut s,
        AgentEvent::ToolStart {
            id: "a".into(),
            name: "Bash".into(),
            input: "{}".into(),
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::ToolStart {
            id: "b".into(),
            name: "Read".into(),
            input: "{}".into(),
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::ToolEnd {
            id: "a".into(),
            output: "ok".into(),
            is_error: true,
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    assert!(
        matches!(&s.messages[1], Msg::Tool { output: Some(o), is_error: true, .. } if o == "ok")
    );
    assert!(matches!(&s.messages[2], Msg::Tool { output: None, .. }));
    apply_event(
        &mut s,
        AgentEvent::Exited {
            code: Some(1),
            stderr_tail: "boom".into(),
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    assert!(fin);
    assert!(matches!(
        &s.messages[2],
        Msg::Tool {
            output: Some(_),
            ..
        }
    ));
    assert!(
        matches!(s.messages.last(), Some(Msg::Status { is_error: true, text, .. }) if text.contains("boom"))
    );
}

#[test]
fn slim_steps_take_their_diff_skip_a_repeated_plan_and_keep_the_context() {
    let mut s = session();
    let mut fin = false;
    let todo = r#"{"todos":[{"content":"Ler","status":"pending"}]}"#;
    for ev in [
        AgentEvent::ToolStart {
            id: "t1".into(),
            name: "TodoWrite".into(),
            input: todo.into(),
        },
        // A mesma lista de novo (sessão retomada): não repete, e o fim vazio dela não vira passo.
        AgentEvent::ToolStart {
            id: "t2".into(),
            name: "TodoWrite".into(),
            input: todo.into(),
        },
        AgentEvent::ToolEnd {
            id: "t2".into(),
            output: String::new(),
            is_error: false,
        },
        AgentEvent::ToolStart {
            id: "e".into(),
            name: "edit".into(),
            input: r#"{"path":"a.rs"}"#.into(),
        },
        AgentEvent::ToolInput {
            id: "e".into(),
            input: r#"{"path":"a.rs","added":2,"removed":1}"#.into(),
        },
        AgentEvent::ToolInput {
            id: "nenhum".into(),
            input: "x".into(),
        },
        AgentEvent::Context {
            used: 1200,
            window: 200_000,
        },
        // O mesmo passo sem a lista igual: entra.
        AgentEvent::ToolStart {
            id: "t3".into(),
            name: "TodoWrite".into(),
            input: r#"{"todos":[]}"#.into(),
        },
        // Fim com conteúdo de um passo que não apareceu: continua visível.
        AgentEvent::ToolEnd {
            id: "zz".into(),
            output: "saiu".into(),
            is_error: false,
        },
    ] {
        apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
    }
    let tools: Vec<(&str, &str)> = s
        .messages
        .iter()
        .filter_map(|m| {
            if let Msg::Tool { id, input, .. } = m {
                Some((id.as_str(), input.as_str()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        tools.iter().map(|t| t.0).collect::<Vec<_>>(),
        ["t1", "e", "t3", "zz"],
        "{tools:?}"
    );
    assert_eq!(tools[1].1, r#"{"path":"a.rs","added":2,"removed":1}"#);
    assert_eq!(
        edit_stats("edit", tools[1].1),
        Some((2, 1)),
        "as contas do Slim valem mais que o texto"
    );
    assert_eq!(s.context, (1200, 200_000));
    assert!(!fin);
}

fn app_with(agent: AgentKind, autonomy: Autonomy) -> (App, u64, u64) {
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), agent, autonomy);
    let sid = st.add_session(pid);
    (App::new(st, None, None), pid, sid)
}

fn run_frame(ctx: &egui::Context, t: f64, f: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut out = ctx.run_ui(input(t, vec![]), f);
    out.textures_delta.clear();
    out
}

fn click_at(ctx: &egui::Context, pos: egui::Pos2, t: f64, mut f: impl FnMut(&mut egui::Ui)) {
    for pressed in [true, false] {
        let ev = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let mut out = ctx.run_ui(input(t, ev), &mut f);
        out.textures_delta.clear();
    }
}

#[test]
fn compact_reads_its_instructions_and_without_an_engine_says_so() {
    assert_eq!(compact_args("/compact"), Some(""));
    assert_eq!(
        compact_args("/compact  foque nos testes "),
        Some("foque nos testes")
    );
    assert_eq!(compact_args("/compactar"), None);
    assert_eq!(compact_args("faça /compact"), None);
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.send(sid, "/compact".into());
    assert!(
        !app.runs.contains_key(&sid),
        "sem motor aberto não começa nada"
    );
    let msgs = &app.store.session(sid).unwrap().messages;
    assert!(matches!(&msgs[0], Msg::User { text, .. } if text == "/compact"));
    assert!(
        matches!(msgs.last(), Some(Msg::Status { text, is_error: false, .. }) if text.contains("/compact depois")),
        "{msgs:?}"
    );
}

#[test]
fn context_notice_renders_resumir_button_and_dispatches_compact_on_click() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("slim-live-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }

    // Warm up animation to t = 1.0 and locate the "Resumir" button bounds via AccessKit.
    let _ = run_frame(&ctx, 0.0, |ui| app.context_notice(ui, sid));
    let out = run_frame(&ctx, 0.5, |ui| app.context_notice(ui, sid));
    let update = out
        .platform_output
        .accesskit_update
        .expect("accesskit update");
    let find_btn = |name: &str| {
        update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some(name) && node.role() == egui::accesskit::Role::Button
            })
            .and_then(|(_, node)| node.bounds())
    };
    assert!(
        find_btn("Continuar em sessão nova").is_some(),
        "expected fresh session button"
    );
    let bounds = find_btn("Resumir").expect("expected Resumir button when session is open");
    let center = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );

    click_at(&ctx, center, 0.6, |ui| app.context_notice(ui, sid));

    let msgs = &app.store.session(sid).unwrap().messages;
    assert!(
        matches!(msgs.first(), Some(Msg::User { text, .. }) if text == "/compact"),
        "clicking Resumir must dispatch /compact: {msgs:?}"
    );
}

#[test]
fn bang_and_native_slash_commands_stay_out_of_the_agent() {
    assert_eq!(bang_command("!ls -la"), Some((false, "ls -la")));
    assert_eq!(
        bang_command("!& npm run build "),
        Some((true, "npm run build"))
    );
    assert_eq!(bang_command("!"), Some((false, "")));
    assert_eq!(bang_command("!!"), None, "\"!!\" é texto");
    assert_eq!(bang_command("oi !ls"), None);
    assert_eq!(native_slash("/mcp trust"), Some("mcp"));
    assert_eq!(native_slash("/jobs"), Some("jobs"));
    assert_eq!(native_slash("/models"), Some("models"));
    for text in ["/compact", "/revisar-pr x", "leia /mcp", "/", "/mcpx"] {
        assert_eq!(native_slash(text), None, "{text:?}");
    }
    let (mut app, pid, sid) = app_with(AgentKind::Slim, Autonomy::ReadOnly);
    let last = |app: &App| match app.store.session(sid).unwrap().messages.last() {
        Some(Msg::Status { text, .. }) => text.clone(),
        other => format!("{other:?}"),
    };
    app.send(sid, "!ls".into());
    assert!(last(&app).contains("Acesso total"), "{}", last(&app));
    app.store.project_mut(pid).unwrap().autonomy = Autonomy::Full;
    app.send(sid, "!ls".into());
    assert!(last(&app).contains("antes de usar o !"), "{}", last(&app));
    app.send(sid, "!& ".into());
    assert_eq!(last(&app), "Use !& COMANDO.");
    app.send(sid, "/jobs".into());
    assert_eq!(
        last(&app),
        "Nenhum comando em segundo plano nesta conversa."
    );
    app.send(sid, "/mcp".into());
    assert!(last(&app).contains("use o /mcp depois"), "{}", last(&app));
    // O Code Mode também roda o "!" (ele tem acesso total).
    app.store.project_mut(pid).unwrap().autonomy = Autonomy::Code;
    app.send(sid, "!ls".into());
    assert!(last(&app).contains("antes de usar o !"), "{}", last(&app));
    app.store.project_mut(pid).unwrap().autonomy = Autonomy::Plan;
    app.send(sid, "!ls".into());
    assert!(
        last(&app).contains("Acesso total e Code Mode"),
        "{}",
        last(&app)
    );
    assert!(
        !app.runs.contains_key(&sid),
        "nenhum deles começou o agente"
    );
}

#[test]
fn mode_command_switches_the_project_mode_like_the_terminal() {
    assert_eq!(mode_arg("code"), Some(Autonomy::Code));
    assert_eq!(mode_arg("auto"), Some(Autonomy::Full));
    assert_eq!(mode_arg("Read-Only"), Some(Autonomy::ReadOnly));
    assert_eq!(mode_arg("readonly"), Some(Autonomy::ReadOnly));
    assert_eq!(mode_arg("plan"), Some(Autonomy::Plan));
    assert_eq!(mode_arg(""), None);
    assert_eq!(mode_arg("edit"), None);
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Full);
    let sid = st.add_session(pid);
    let sid2 = st.add_session(pid);
    let mut app = App::new(st, None, None);
    let mode = |app: &App| app.effective_autonomy(Some(sid), pid);
    app.send(sid, "/mode code".into());
    assert_eq!(mode(&app), Autonomy::Code);
    assert_eq!(app.session_mode(sid), slim_core::OperatingMode::Code);
    assert_eq!(
        app.store.project(pid).unwrap().autonomy,
        Autonomy::Full,
        "trocar modo numa conversa não muda o padrão do projeto"
    );
    assert_eq!(
        app.effective_autonomy(Some(sid2), pid),
        Autonomy::Full,
        "nem afeta outras conversas do mesmo projeto"
    );
    app.send(sid, "/mode auto".into());
    assert_eq!(mode(&app), Autonomy::Full);
    app.send(sid, "/mode turbo".into());
    assert_eq!(
        mode(&app),
        Autonomy::Full,
        "modo que não existe não muda nada"
    );
    assert!(
        matches!(app.store.session(sid).unwrap().messages.last(), Some(Msg::Status { text, .. }) if text == "Uso: /mode auto|read-only|plan|code")
    );
    // Num agente sem o modo Code, "/mode code" só explica o uso.
    app.store.project_mut(pid).unwrap().agent = AgentKind::Mock;
    app.send(sid, "/mode code".into());
    assert_eq!(mode(&app), Autonomy::Full);
    assert!(
        !app.runs.contains_key(&sid),
        "trocar de modo não começa o agente"
    );
}

#[test]
fn notices_from_an_engine_reach_only_their_conversation() {
    use crate::slim::Notice;
    let dir = PathBuf::from("/tmp/proj-avisos");
    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Full);
    let sid = st.add_session(pid);
    let s = st.session_mut(sid).unwrap();
    s.agent_session = Some("tui-avisos".into());
    s.agent_session_kind = Some(AgentKind::Slim);
    let mut app = App::new(st, None, None);
    app.apply_notice(
        &dir,
        "tui-avisos",
        Notice::Text {
            text: "mcp: docs falhou".into(),
            is_error: true,
        },
    );
    app.apply_notice(
        &dir,
        "tui-avisos",
        Notice::JobOutput {
            id: "job_1".into(),
            command: "npm run dev".into(),
            text: "pronto".into(),
        },
    );
    app.apply_notice(
        &dir,
        "tui-avisos",
        Notice::JobOutput {
            id: "job_2".into(),
            command: String::new(),
            text: " ".into(),
        },
    );
    // O navegador já abriu (o Slim abriu): não abre de novo. Endereço que não é web nunca abre.
    app.apply_notice(
        &dir,
        "tui-avisos",
        Notice::McpLogin {
            name: "web".into(),
            url: "https://exemplo.invalid/login".into(),
            opened: true,
        },
    );
    app.apply_notice(
        &dir,
        "tui-avisos",
        Notice::McpLogin {
            name: "web".into(),
            url: "file:///etc/passwd".into(),
            opened: false,
        },
    );
    app.apply_notice(
        &dir,
        "outra-sessao",
        Notice::Text {
            text: "de ninguém".into(),
            is_error: false,
        },
    );
    app.apply_notice(
        Path::new("/outra/pasta"),
        "tui-avisos",
        Notice::Text {
            text: "de outra pasta".into(),
            is_error: false,
        },
    );
    let msgs = &app.store.session(sid).unwrap().messages;
    assert_eq!(msgs.len(), 5, "{msgs:?}");
    assert!(
        matches!(&msgs[0], Msg::Status { text, is_error: true, .. } if text == "mcp: docs falhou")
    );
    assert!(
        matches!(&msgs[1], Msg::Tool { name, input, output: Some(o), .. } if name == "shell" && input == r#"{"command":"npm run dev"}"# && o == "pronto")
    );
    assert!(
        matches!(&msgs[2], Msg::Tool { input, output: Some(o), .. } if input == r#"{"command":"job_2"}"# && o == "(sem saída até agora)")
    );
    assert!(matches!(&msgs[3], Msg::Status { text, .. } if text.contains("página que abriu")));
    assert!(
        matches!(&msgs[4], Msg::Status { text, .. } if text.ends_with("abra no navegador: file:///etc/passwd"))
    );
    assert!(!open_url("file:///etc/passwd") && !open_url("javascript:alert(1)"));
}

#[test]
fn a_finished_background_job_replaces_the_step_that_launched_it() {
    let mut s = session();
    let mut fin = false;
    let outputs = |s: &store::Session| -> Vec<Option<String>> {
        s.messages
            .iter()
            .filter_map(|m| {
                if let Msg::Tool { output, .. } = m {
                    Some(output.clone())
                } else {
                    None
                }
            })
            .collect()
    };
    apply_event(
        &mut s,
        AgentEvent::ToolStart {
            id: "j".into(),
            name: "shell".into(),
            input: r#"{"command":"sleep 5"}"#.into(),
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::ToolEnd {
            id: "j".into(),
            output: "job_1 iniciado".into(),
            is_error: false,
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::ToolEnd {
            id: "j".into(),
            output: "pronto".into(),
            is_error: true,
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    assert_eq!(
        outputs(&s),
        [Some("pronto".to_string())],
        "a saída final fica no mesmo passo"
    );
    assert!(matches!(
        s.messages.last(),
        Some(Msg::Tool { is_error: true, .. })
    ));
    // Um fim vazio depois não apaga a saída.
    apply_event(
        &mut s,
        AgentEvent::ToolEnd {
            id: "j".into(),
            output: String::new(),
            is_error: false,
        },
        Some(AgentKind::Slim),
        &mut fin,
    );
    assert_eq!(outputs(&s), [Some("pronto".to_string())]);
}

#[test]
fn steered_and_returned_messages_move_between_the_chat_and_the_queue() {
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    let user_texts = |app: &App| -> Vec<String> {
        app.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .filter_map(|m| {
                if let Msg::User { text, .. } = m {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect()
    };
    tx.send(AgentEvent::Activity("Conferindo o login".into()))
        .unwrap();
    tx.send(AgentEvent::Paused(Some("sem rede".into())))
        .unwrap();
    tx.send(AgentEvent::Steered("mais curto".into())).unwrap();
    app.pump();
    assert_eq!(user_texts(&app), ["mais curto"]);
    assert_eq!(
        app.activity.get(&sid).map(String::as_str),
        Some("Conferindo o login")
    );
    assert_eq!(app.paused.get(&sid).map(String::as_str), Some("sem rede"));
    // O que já estava na fila vai depois do que o Slim devolveu.
    app.queued.insert(sid, vec!["depois".into()]);
    tx.send(AgentEvent::Paused(None)).unwrap();
    tx.send(AgentEvent::TextDelta("ok".into())).unwrap();
    tx.send(AgentEvent::Requeue {
        text: "mais curto".into(),
        shown: true,
    })
    .unwrap();
    tx.send(AgentEvent::Requeue {
        text: "e em pt".into(),
        shown: false,
    })
    .unwrap();
    app.pump();
    assert!(user_texts(&app).is_empty(), "a devolvida sai da conversa");
    assert_eq!(
        app.queued.get(&sid).cloned(),
        Some(vec!["mais curto\n\ne em pt\n\ndepois".to_string()])
    );
    assert!(
        !app.activity.contains_key(&sid),
        "o conteúdo que chega substitui a atividade"
    );
    assert!(!app.paused.contains_key(&sid));
    assert!(app.runs.contains_key(&sid));
}

#[test]
fn commands_written_while_the_agent_works_run_now_or_wait_and_stay_apart_in_the_queue() {
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    let (h, _tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    let user_texts = |app: &App| -> Vec<String> {
        app.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .filter_map(|m| {
                if let Msg::User { text, .. } = m {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect()
    };
    // Um `!` comum espera o fim da execução: o texto fica no campo.
    assert_eq!(app.command_while_running(sid, "!ls"), Some(false));
    assert!(!app.steer(sid, "!ls".into()));
    assert!(user_texts(&app).is_empty());
    // `!&` roda já, na conversa (aqui o modo recusa), sem entrar na fila.
    assert_eq!(app.command_while_running(sid, "!& sleep 1"), Some(true));
    assert_eq!(user_texts(&app), ["!& sleep 1"]);
    // `/compact` antes de o Slim abrir a sessão: espera.
    assert_eq!(app.command_while_running(sid, "/compact"), Some(false));
    // Texto e skills seguem como mensagem.
    assert_eq!(app.command_while_running(sid, "oi"), None);
    assert_eq!(app.command_while_running(sid, "/revisar"), None);
    assert!(app.queued.is_empty() && app.runs.contains_key(&sid));
    // Na fila, textos seguidos vão juntos e um comando vai sozinho.
    for t in ["um", "dois", "/revisar", "três"] {
        app.enqueue(sid, t.into());
    }
    assert_eq!(app.queued[&sid], ["um\n\ndois", "/revisar", "três"]);
    // O que o Slim devolveu vai na frente.
    app.queue_front(sid, vec!["devolvida".into(), "!& ls".into()]);
    assert_eq!(
        app.queued[&sid],
        ["devolvida", "!& ls", "um\n\ndois", "/revisar", "três"]
    );
    app.queue_front(sid, vec!["outra".into()]);
    assert_eq!(
        app.queued[&sid][0], "outra\n\ndevolvida",
        "texto com texto junta"
    );
    assert!(
        is_command("  /mcp") && is_command("!ls") && is_command("!& ls") && !is_command("oi /mcp")
    );
}

#[test]
fn after_a_stop_the_queue_waits_for_the_person() {
    let (mut app, sid, dir) = mock_app("parada");
    app.store.selected_session = Some(sid);
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    app.enqueue(sid, "depois".into());
    app.stop(sid);
    assert!(
        app.stopping.contains(&sid),
        "parar marca feedback imediato antes do motor encerrar"
    );
    assert_eq!(app.activity.get(&sid).map(String::as_str), Some("Parando…"));
    // Evento tardio de atividade não sobrescreve o estado de parada.
    tx.send(AgentEvent::Activity("Pensando".into())).unwrap();
    app.pump();
    assert_eq!(app.activity.get(&sid).map(String::as_str), Some("Parando…"));
    tx.send(AgentEvent::Requeue {
        text: "em trânsito".into(),
        shown: false,
    })
    .unwrap();
    tx.send(AgentEvent::Exited {
        code: None,
        stderr_tail: String::new(),
    })
    .unwrap();
    app.pump();
    assert!(
        !app.stopping.contains(&sid),
        "encerramento limpa o estado de parada"
    );
    app.send_queued();
    assert!(
        !app.busy(sid),
        "parada pela pessoa, a fila não anda sozinha"
    );
    assert_eq!(app.queued[&sid], ["em trânsito\n\ndepois"]);
    // A pessoa manda outra mensagem: a fila volta a andar depois dela.
    app.composer = "agora".into();
    app.submit_composer();
    assert!(app.busy(sid) && !app.queue_held.contains(&sid));
    let replies = |a: &App| -> Vec<String> {
        a.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .filter_map(|m| {
                if let Msg::Assistant { text } = m {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .filter(|t| t.starts_with("Recebi"))
            .collect()
    };
    let t0 = Instant::now();
    while (replies(&app).len() < 2 || app.busy(sid)) && t0.elapsed() < Duration::from_secs(10) {
        app.pump();
        app.send_queued();
        std::thread::sleep(Duration::from_millis(5));
    }
    // O agente de teste responde com a primeira linha; a mensagem inteira está na conversa.
    assert_eq!(replies(&app), ["Recebi: agora", "Recebi: em trânsito"]);
    assert!(
        app.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .any(|m| matches!(m, Msg::User { text, .. } if text == "em trânsito\n\ndepois"))
    );
    assert!(app.queued.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_session_that_needs_recovery_offers_it_and_sends_the_message_again() {
    use crate::slim::Recovery;
    let (mut app, sid, dir) = mock_app("recuperar");
    let push_user = |app: &mut App, text: &str| {
        app.store
            .session_mut(sid)
            .unwrap()
            .messages
            .push(Msg::User {
                text: text.into(),
                at_ms: 0,
                model: String::new(),
            })
    };
    let statuses = |app: &App| -> Vec<(String, bool)> {
        app.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .filter_map(|m| {
                if let Msg::Status { text, is_error, .. } = m {
                    Some((text.clone(), *is_error))
                } else {
                    None
                }
            })
            .collect()
    };
    let refused = |app: &mut App, kind| {
        let (h, tx) = crate::slim::scripted_run();
        app.runs.insert(sid, h);
        tx.send(AgentEvent::NeedsRecovery(kind)).unwrap();
        tx.send(AgentEvent::Error(
            "resume requires explicit recovery".into(),
        ))
        .unwrap();
        tx.send(AgentEvent::Exited {
            code: Some(1),
            stderr_tail: String::new(),
        })
        .unwrap();
        app.pump();
    };
    push_user(&mut app, "a pergunta");
    refused(&mut app, Recovery::Repair);
    let r = &app.recover[&sid];
    assert_eq!(
        (r.kind, r.resend.as_deref(), r.confirm, r.rx.is_none()),
        (Recovery::Repair, Some("a pergunta"), false, true)
    );
    assert!(!app.busy(sid));
    // Recuperada: a mensagem que não foi vai de novo.
    let (ok, rx) = std::sync::mpsc::channel();
    app.recover.get_mut(&sid).unwrap().rx = Some(rx);
    ok.send(Ok(())).unwrap();
    app.poll_recovery();
    assert!(app.recover.is_empty() && app.busy(sid));
    assert!(statuses(&app).contains(&(
        "Sessão recuperada; a mensagem foi de novo.".to_string(),
        false
    )));
    let t0 = Instant::now();
    while app.busy(sid) && t0.elapsed() < Duration::from_secs(10) {
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.busy(sid));
    // Um comando a pessoa repete; a falha da recuperação fica na conversa.
    push_user(&mut app, "/mcp");
    refused(&mut app, Recovery::AbandonPending);
    assert_eq!(app.recover[&sid].resend, None);
    let (fail, rx) = std::sync::mpsc::channel();
    app.recover.get_mut(&sid).unwrap().rx = Some(rx);
    fail.send(Err("arquivo travado".into())).unwrap();
    app.poll_recovery();
    assert!(app.recover.is_empty() && !app.busy(sid));
    assert_eq!(
        statuses(&app).last(),
        Some(&(
            "Não consegui recuperar a sessão: arquivo travado".to_string(),
            true
        ))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_the_app_with_background_commands_asks_first() {
    let mut app = App::new(Store::default(), None, None);
    let ctx = headless();
    let close = || {
        let mut raw = input(0.0, vec![]);
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        raw
    };
    let cancelled = |out: &egui::FullOutput| {
        out.viewport_output
            .values()
            .any(|v| v.commands.contains(&egui::ViewportCommand::CancelClose))
    };
    let jobs = crate::slim::FakeJobs::new(2);
    // Sem pedido de fechar, nada muda.
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| app.guard_close(ui.ctx()));
    // O primeiro quadro traz o atlas de fontes; sem janela para aplicá-lo, ele é descartado.
    out.textures_delta.clear();
    assert!(!cancelled(&out) && app.dlg.dialog.is_none());
    // Fechar com comandos rodando: o app pergunta antes (eles param junto).
    let out = ctx.run_ui(close(), |ui| app.guard_close(ui.ctx()));
    assert!(cancelled(&out));
    assert!(
        matches!(app.dlg.dialog, Some(Dialog::CloseApp { jobs }) if jobs >= 2),
        "pelo menos os dois deste teste"
    );
    // Confirmado: fecha sem perguntar de novo.
    app.dlg.dialog = None;
    app.close_confirmed = true;
    let out = ctx.run_ui(close(), |ui| app.guard_close(ui.ctx()));
    assert!(!cancelled(&out) && app.dlg.dialog.is_none());
    drop(jobs);
}

#[test]
fn effort_levels_of_a_model_outside_the_catalog_come_from_slim() {
    use slim_core::provider::ProviderKind as K;
    assert_eq!(
        known_effort_levels(K::ClinePass, "deepseek-v4-pro"),
        Some(&["high", "max"][..])
    );
    assert_eq!(
        known_effort_levels(K::OpenDesign, "vendor/deepseek-v4-flash"),
        Some(&["high", "max"][..])
    );
    assert_eq!(
        known_effort_levels(K::ClinePass, "modelo-digitado"),
        None,
        "sem ajuste conhecido, a escolha é da pessoa"
    );
    assert_eq!(
        known_effort_levels(K::Anthropic, "claude-opus-4-6"),
        Some(&["low", "medium", "high", "max"][..])
    );
    assert_eq!(
        known_effort_levels(K::Anthropic, "claude-haiku-4-5"),
        Some(&[][..]),
        "o modelo não tem esse ajuste"
    );
    assert_eq!(known_effort_levels(K::OpenCodeGo, "nao-existe"), None);
    assert_eq!(known_effort_levels(K::OpenAiCompatible, "qualquer"), None);
    let app = App::new(Store::default(), None, None);
    let p = Some(slim_tui::api::LoginProvider::ClinePass);
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, p, "vendor-x/deepseek-v4-pro"),
        ["high", "max"]
    );
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, p, "modelo-digitado-x"),
        ["low", "medium", "high", "xhigh", "max", "ultra"],
        "fora do catálogo o Off não aparece: ele depende da lane Devin"
    );
    assert_eq!(
        jobs_stop_text(1),
        "O comando em segundo plano que está rodando vai parar."
    );
    assert_eq!(
        jobs_stop_text(3),
        "Os 3 comandos em segundo plano que estão rodando vão parar."
    );
}

#[test]
fn session_id_records_agent_kind_and_done_suppresses_exit_note() {
    let mut s = session();
    let mut fin = false;
    apply_event(
        &mut s,
        AgentEvent::SessionId("z".into()),
        Some(AgentKind::Slim),
        &mut fin,
    );
    assert_eq!(s.agent_session.as_deref(), Some("z"));
    assert_eq!(s.agent_session_kind, Some(AgentKind::Slim));
    apply_event(
        &mut s,
        AgentEvent::Done {
            summary: "1 s".into(),
            is_error: false,
        },
        None,
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::Exited {
            code: Some(0),
            stderr_tail: String::new(),
        },
        None,
        &mut fin,
    );
    assert_eq!(
        s.messages
            .iter()
            .filter(|m| matches!(m, Msg::Status { .. }))
            .count(),
        1
    );
}

#[test]
fn live_deltas_grow_the_last_message_and_a_clean_exit_after_an_error_adds_nothing() {
    let mut s = session();
    let mut fin = false;
    s.messages.push(Msg::User {
        text: "x".into(),
        at_ms: 0,
        model: String::new(),
    });
    for ev in [
        AgentEvent::ThinkingDelta("pen".into()),
        AgentEvent::ThinkingDelta("sando".into()),
        AgentEvent::TextDelta("Olá".into()),
        AgentEvent::Beat,
        AgentEvent::TextDelta(", mundo".into()),
        AgentEvent::ToolStart {
            id: "a".into(),
            name: "read".into(),
            input: "a.txt".into(),
        },
        AgentEvent::TextDelta("Fim".into()),
    ] {
        apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
    }
    assert!(matches!(&s.messages[1], Msg::Thinking { text, .. } if text == "pensando"));
    assert!(matches!(&s.messages[2], Msg::Assistant { text } if text == "Olá, mundo"));
    assert!(matches!(&s.messages[4], Msg::Assistant { text } if text == "Fim"));
    assert_eq!(s.messages.len(), 5);
    apply_event(
        &mut s,
        AgentEvent::Error("sem login".into()),
        None,
        &mut fin,
    );
    apply_event(
        &mut s,
        AgentEvent::Exited {
            code: Some(0),
            stderr_tail: String::new(),
        },
        None,
        &mut fin,
    );
    assert!(fin);
    assert!(
        matches!(s.messages.last(), Some(Msg::Status { text, is_error: true, .. }) if text == "sem login")
    );
    assert_eq!(s.messages.len(), 6);
}

#[test]
fn submit_without_project_does_not_create_session() {
    let mut app = App::new(Store::default(), None, None);
    app.composer = "oi".into();
    app.submit_composer();
    assert!(app.store.sessions.is_empty());
    assert_eq!(app.composer, "oi");
}

#[test]
fn submit_with_missing_folder_reports_error_in_session() {
    let mut st = Store::default();
    let pid = st.add_project(
        "A",
        PathBuf::from("/nao/existe/projeto"),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let mut app = App::new(st, None, None);
    app.draft_project = Some(pid);
    app.composer = "olá".into();
    app.submit_composer();
    let s = &app.store.sessions[0];
    assert_eq!(s.title, "olá");
    assert!(matches!(
        s.messages.last(),
        Some(Msg::Status { is_error: true, .. })
    ));
    assert!(app.runs.is_empty());
}

#[test]
fn inline_code_split_handles_unbalanced_backticks() {
    let parts = |s: &str| -> Vec<(String, bool)> {
        inline_spans(s)
            .into_iter()
            .map(|sp| (sp.text, sp.code))
            .collect()
    };
    assert_eq!(
        parts("use `ls` agora"),
        vec![
            ("use ".into(), false),
            ("ls".into(), true),
            (" agora".into(), false)
        ]
    );
    assert_eq!(parts("a `b"), vec![("a `b".into(), false)]);
    assert_eq!(parts("``"), vec![("``".into(), false)]);
}

#[test]
fn tool_icons_and_durations() {
    assert_eq!(tool_icon("Bash").1, "Rodou");
    assert_eq!(tool_icon("shell_job"), (">_", "Leu a saída".to_string()));
    assert_eq!(running_verb("Leu a saída"), "Lendo a saída");
    assert_eq!(tool_icon("mcp__x__y").1, "mcp__x__y");
    // O programa do modo Code e as chamadas que ele faz, com os verbos do terminal.
    assert_eq!(
        tool_icon("codemode"),
        ("code", "Executou programa".to_string())
    );
    assert_eq!(running_verb("Executou programa"), "Executando programa");
    assert_eq!(run_noun("Executou programa", 3), "3 programas");
    assert_eq!(tool_icon("code_intel"), ("⌕", "Analisou".to_string()));
    assert_eq!(running_verb("Analisou"), "Analisando");
    assert_eq!(tool_icon("mcp"), ("plug", "Chamou".to_string()));
    assert_eq!(running_verb("Chamou"), "Chamando");
    assert!(
        !is_edit_tool("codemode"),
        "o programa não é edição: as edições dele são passos próprios"
    );
    assert_eq!(fmt_secs(5), "5 s");
    assert_eq!(fmt_secs(125), "2 min 5 s");
}

#[test]
fn the_logo_ring_keeps_its_proportion_and_a_visible_line() {
    // Grande: a mesma razão linha/raio do ícone (6,5 para 42,5).
    assert!((logo_ring_width(42.5) - 6.5).abs() < 1e-4);
    // Pequeno (a marca de 14 px ao lado do modelo): a linha não afina abaixo de 1,3 px.
    assert_eq!(logo_ring_width(7.0), 1.3);
}

#[test]
fn step_times_start_at_one_second() {
    assert_eq!(step_took(1_000, 1_999), "", "menos de 1 s é ruído");
    assert_eq!(step_took(1_000, 2_000), "1,0 s");
    assert_eq!(step_took(1_000, 5_200), "4,2 s");
    assert_eq!(step_took(0, 9_000), "", "sem começo conhecido");
    assert_eq!(step_took(5_000, 1_000), "", "relógio voltou");
}

#[test]
fn work_titles_skip_zero_seconds_and_name_thinking_only_blocks() {
    assert_eq!(
        work_title(false, Some(42), 4, None),
        "Trabalhou por 42 s, 4 passos"
    );
    assert_eq!(work_title(false, Some(0), 2, None), "2 passos");
    assert_eq!(work_title(false, None, 1, None), "1 passo");
    assert_eq!(work_title(false, Some(3), 0, None), "Pensou por 3 s");
    assert_eq!(work_title(false, Some(0), 0, None), "Pensou");
    assert_eq!(work_title(true, Some(53), 3, None), "Trabalhando há 53 s");
    assert_eq!(
        work_title(true, Some(13), 3, Some("conectando ao provedor")),
        "Trabalhando há 13 s: conectando ao provedor"
    );
    assert_eq!(work_title(true, Some(0), 0, None), "Trabalhando…");
    assert_eq!(
        work_title(true, None, 0, Some("lendo app.rs")),
        "Trabalhando: lendo app.rs"
    );
}

#[test]
fn narration_is_a_reply_the_agent_kept_working_after() {
    let user = || Msg::User {
        text: "oi".into(),
        at_ms: 1,
        model: String::new(),
    };
    let said = |t: &str| Msg::Assistant { text: t.into() };
    let step = || Msg::Tool {
        id: "1".into(),
        name: "Read".into(),
        input: "{}".into(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 1,
        ended_ms: 2,
    };
    let done = || Msg::Status {
        text: "Concluído".into(),
        is_error: false,
        at_ms: 3,
    };
    let thought = || Msg::Thinking {
        text: "hm".into(),
        at_ms: 2,
    };
    let msgs = vec![
        user(),
        said("vou ler"),
        step(),
        said("agora"),
        thought(),
        said("pronto"),
        done(),
        user(),
        said("só isso"),
        user(),
        said("ao vivo"),
    ];
    let narr: Vec<bool> = (0..msgs.len())
        .map(|i| matches!(msgs[i], Msg::Assistant { .. }) && is_narration(&msgs, i))
        .collect();
    assert!(narr[1] && narr[3], "seguiu trabalhando depois");
    assert!(!narr[5], "a última do turno, mesmo com o status depois");
    assert!(!narr[8], "o próximo pedido encerra o turno");
    assert!(!narr[10], "a que ainda chega é a última até aqui");
}

#[test]
fn a_failed_step_shows_its_exit_code_and_the_line_that_explains() {
    let own = |(c, w): (Option<&str>, Option<&str>)| (c.map(String::from), w.map(String::from));
    // Shell: o código e a linha de erro do stderr, não o "exit 1" sozinho.
    let shell = "exit 1\nstdout:\ncompilando\nstderr:\nwarning: x\nerror[E0425]: cannot find value `y`\n  --> src/a.rs:3\n";
    assert_eq!(
        failure_line(shell),
        own((Some("exit 1"), Some("error[E0425]: cannot find value `y`")))
    );
    // "stderr:" colado na última linha do stdout e a linha de captura ficam de fora.
    let glued = "exit 2\nstdout:\nok 1stderr:\nsem saída útil\ncapture_complete=true\n";
    assert_eq!(
        failure_line(glued),
        own((Some("exit 2"), Some("sem saída útil")))
    );
    // Sem linha de erro: a última do stderr; sem stderr, a última com erro do stdout.
    assert_eq!(
        failure_line("exit 1\nstdout:\n\nstderr:\na\nb\n"),
        own((Some("exit 1"), Some("b")))
    );
    assert_eq!(
        failure_line("exit 1\nstdout:\nnpm ERR! missing script\nfim\nstderr:\n"),
        own((Some("exit 1"), Some("npm ERR! missing script")))
    );
    // Mensagem solta (outra ferramenta): a linha de erro, senão a primeira.
    assert_eq!(
        failure_line("Traceback:\n  File x\nValueError: ruim"),
        own((None, Some("ValueError: ruim")))
    );
    assert_eq!(
        failure_line("arquivo sumiu\ndetalhe"),
        own((None, Some("arquivo sumiu")))
    );
    // Só o código, e nada.
    assert_eq!(
        failure_line("exit 127\nstdout:\nstderr:\n"),
        own((Some("exit 127"), None))
    );
    assert_eq!(failure_line("  \n"), (None, None));
    // "exit" que não é código fica como mensagem; linha enorme corta.
    assert_eq!(
        failure_line("exit now please"),
        own((None, Some("exit now please")))
    );
    // O programa que falhou: o erro dele, sem o recado para o modelo.
    let failed = "codemode failed after 0 tool call(s); stored values and prior tool effects remain, do not replay the cell automatically.\nError: Unexpected identifier 'pathsFound'\n    at eval_script:44:22";
    assert_eq!(
        step_failure("codemode", failed),
        own((None, Some("Unexpected identifier 'pathsFound'")))
    );
    assert_eq!(
        step_failure("shell", "exit 1\nstdout:\nstderr:\nruim\n"),
        own((Some("exit 1"), Some("ruim")))
    );
    assert_eq!(
        program_note("null\nconsole:\n\npatched a.swift; 2 edits applied").as_deref(),
        Some("patched a.swift; 2 edits applied")
    );
    assert_eq!(
        program_note("{\"ok\":true}\nconsole:\nlog").as_deref(),
        Some("{\"ok\":true}")
    );
    assert_eq!(program_note("null"), None);
    assert_eq!(program_note(""), None);
    assert_eq!(
        program_note(&"x".repeat(200)).map(|n| n.chars().count()),
        Some(61)
    );
    let long = "e".repeat(300);
    assert_eq!(failure_line(&long).1.map(|w| w.chars().count()), Some(201));
}

#[test]
fn codemode_children_groups_both_slim_core_batch_prefixed_and_direct_ids() {
    let tool = |id: &str, name: &str| Msg::Tool {
        id: id.into(),
        name: name.into(),
        input: String::new(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 0,
        ended_ms: 1,
    };
    let steps = vec![
        tool("call_abc", "codemode"),
        tool("slim-batch-0-1:call_abc:1", "read"),
        tool("slim-batch-0-1:call_abc:2", "patch"),
        // Não deve casar com sufixo parcial nem outro call_id.
        tool("slim-batch-0-1:other_call_abc:3", "read"),
        tool("code-1", "codemode"),
        tool("code-1:1", "glob"),
    ];
    assert_eq!(codemode_children(&steps, 0), 2);
    assert_eq!(codemode_children(&steps, 4), 1);
    assert!(!is_codemode_child_id(
        "call_abc",
        "slim-batch-0-1:other_call_abc:3"
    ));
    assert!(!is_codemode_child_id("call_abc", "call_abc"));
}

#[test]
fn job_notices_read_as_background_steps() {
    let j = job_notice("shell-183 · falhou · exit 1 · 4s").expect("aviso de job");
    assert_eq!(
        (j.id, j.outcome.as_str(), j.secs, j.failed),
        ("shell-183", "falhou · exit 1", Some(4), true)
    );
    let j = job_notice(" shell-7 · cancelado ").expect("sem tempo");
    assert_eq!(
        (j.outcome.as_str(), j.secs, j.failed),
        ("cancelado", None, false)
    );
    assert!(job_notice("shell-9 · perdido · 12s").is_some_and(|j| j.failed && j.secs == Some(12)));
    for not in [
        "shell-183",
        "shell-x · falhou",
        "shell- · falhou",
        "Concluído",
        "shell-1 · falhou\nmais",
        "Resumindo · shell-1 · falhou",
    ] {
        assert!(job_notice(not).is_none(), "{not:?}");
    }
}

#[test]
fn the_changes_card_only_closes_the_turn() {
    let user = || Msg::User {
        text: "oi".into(),
        at_ms: 1,
        model: String::new(),
    };
    let step = || Msg::Tool {
        id: "1".into(),
        name: "Edit".into(),
        input: "{}".into(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 1,
        ended_ms: 2,
    };
    let said = || Msg::Assistant {
        text: "pronto".into(),
    };
    let status = |t: &str| Msg::Status {
        text: t.into(),
        is_error: false,
        at_ms: 3,
    };
    let error = || Msg::Status {
        text: "caiu".into(),
        is_error: true,
        at_ms: 3,
    };
    let hosts = |msgs: &[Msg], running: bool| -> Vec<usize> {
        (0..msgs.len())
            .filter(|&i| hosts_changes_card(msgs, i, running))
            .collect()
    };
    // Um aviso no meio do turno (job, compactação) não leva; o "Concluído" do fim leva.
    let msgs = vec![
        user(),
        step(),
        status("shell-1 · falhou · exit 1 · 4s"),
        status("Resumindo"),
        step(),
        said(),
        status("Concluído: US$ 0,01"),
    ];
    assert_eq!(hosts(&msgs, false), vec![6]);
    // Avisos de job depois do fim e antes dele não mudam quem leva.
    let msgs = vec![
        user(),
        step(),
        said(),
        status("shell-1 · falhou · 4s"),
        status("Concluído"),
        status("shell-2 · cancelado"),
    ];
    assert_eq!(hosts(&msgs, false), vec![4]);
    // Sem "Concluído": o primeiro status do fim que não é erro, e só depois que o agente parou.
    let msgs = vec![
        user(),
        step(),
        said(),
        error(),
        status("O agente terminou."),
        status("outra"),
    ];
    assert_eq!(hosts(&msgs, false), vec![4]);
    assert!(
        hosts(&msgs, true).is_empty(),
        "rodando, um aviso no fim ainda não fecha o turno"
    );
    // Rodando mas com um turno novo depois: o turno antigo já fechou.
    let msgs = vec![user(), step(), status("O agente terminou."), user(), step()];
    assert_eq!(hosts(&msgs, true), vec![2]);
    // Só erro no fim: o erro leva o cartão (os arquivos mudados não somem).
    assert_eq!(hosts(&[user(), step(), error(), error()], false), vec![2]);
}

#[test]
fn replies_take_the_time_of_what_came_next_and_turns_mark_a_model_switch() {
    let user = |m: &str| Msg::User {
        text: "oi".into(),
        at_ms: 1,
        model: m.into(),
    };
    let said = || Msg::Assistant { text: "ok".into() };
    let step = |at: u64| Msg::Tool {
        id: "1".into(),
        name: "Read".into(),
        input: "{}".into(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: at,
        ended_ms: at + 1,
    };
    let done = |at: u64| Msg::Status {
        text: "Concluído".into(),
        is_error: false,
        at_ms: at,
    };
    let msgs = vec![
        user("A"),
        said(),
        step(0),
        step(50),
        done(90),
        user("A"),
        said(),
        user("B"),
        said(),
        done(0),
        user(""),
        user("B"),
    ];
    assert_eq!(
        reply_time(&msgs, 1),
        Some(50),
        "o primeiro com hora (o passo sem hora fica de fora)"
    );
    assert_eq!(
        reply_time(&msgs, 6),
        None,
        "o próximo pedido encerra a busca"
    );
    assert_eq!(reply_time(&msgs, 8), None);
    assert_eq!(model_switch(&msgs, 0), None, "o primeiro pedido não troca");
    assert_eq!(model_switch(&msgs, 5), None, "o mesmo modelo");
    assert_eq!(model_switch(&msgs, 7), Some("B"));
    assert_eq!(model_switch(&msgs, 10), None, "sem modelo");
    assert_eq!(
        model_switch(&msgs, 11),
        None,
        "compara com o último que tinha modelo"
    );
    assert_eq!(model_switch(&msgs, 1), None, "não é pedido");
    assert_eq!(
        answer_label("GPT-5.6 Sol", "GPT-5.6 Sol"),
        "Slim",
        "o modelo de agora já está no seletor"
    );
    assert_eq!(
        answer_label("Kimi K3", "GPT-5.6 Sol"),
        "Slim · Kimi K3",
        "outro modelo: nomeia"
    );
}

#[test]
fn long_messages_fold_and_attachments_read_as_chips() {
    assert_eq!(user_preview("curta"), None);
    let lines: String = (1..=30).map(|n| format!("linha {n}\n")).collect();
    let head = user_preview(&lines).expect("30 linhas recolhem");
    assert_eq!(head.lines().count(), 10);
    assert!(head.ends_with("linha 10"));
    assert_eq!(
        user_preview(&(1..=14).map(|n| format!("l{n}\n")).collect::<String>()),
        None,
        "pouco a esconder"
    );
    let words = "palavra ".repeat(200);
    let head = user_preview(&words).expect("1600 letras recolhem");
    assert!(
        head.chars().count() <= 700 && head.ends_with("palavra"),
        "corta num espaço: {head:?}"
    );
    let note = "Foi junto com a mensagem:\n• src/app.rs (12 KB)\n• a saída de !cargo test\n• notas.md (3 KB: cortado, o modelo recebeu só o começo do arquivo)";
    let items = attachment_items(note).expect("anexos");
    assert_eq!(
        items
            .iter()
            .map(|(n, _, sh)| (n.as_str(), *sh))
            .collect::<Vec<_>>(),
        vec![
            ("app.rs", false),
            ("!cargo test", true),
            ("notas.md", false)
        ]
    );
    assert_eq!(items[0].1, "src/app.rs (12 KB)");
    assert!(attachment_items("Foi junto com a mensagem:").is_none());
    assert!(attachment_items("Concluído").is_none());
    assert!(is_aside(note) && is_aside("shell-1 · falhou") && !is_aside("Concluído"));
}

#[test]
fn file_paths_in_code_spans_and_code_blocks_open_in_the_panel() {
    for (code, path) in [
        ("src/app.rs", "src/app.rs"),
        ("Cargo.toml", "Cargo.toml"),
        ("src/a.rs:42", "src/a.rs"),
        ("src/a.rs:42:7", "src/a.rs"),
        ("./web/index.tsx", "./web/index.tsx"),
        ("assets/logo.svg", "assets/logo.svg"),
        (
            "/Users/thiagomacbookpro/Slim/analysis_outputs/2026-11-25-RELATORIO-PERFORMANCE-58-OPORTUNIDADES.md",
            "/Users/thiagomacbookpro/Slim/analysis_outputs/2026-11-25-RELATORIO-PERFORMANCE-58-OPORTUNIDADES.md",
        ),
        (
            "/Users/thiagomacbookpro/Documents/Craft Anything/app/src/app.rs#L10-L20",
            "/Users/thiagomacbookpro/Documents/Craft Anything/app/src/app.rs",
        ),
        ("~/Slim/README.md", "~/Slim/README.md"),
    ] {
        assert_eq!(file_ref(code), Some(path), "{code}");
    }
    for not in [
        "self.store",
        "cargo test",
        "https://x.com/a.rs",
        "src/",
        "v1.2",
        "fmt_ms",
        "a.b.c()",
        "@types/node",
        "x:y.rs",
        "",
    ] {
        assert_eq!(file_ref(not), None, "{not:?}");
    }
    assert_eq!(code_info("rust"), ("rust", None));
    assert_eq!(code_info("rust:src/app.rs"), ("rust", Some("src/app.rs")));
    assert_eq!(code_info("src/app.rs"), ("rs", Some("src/app.rs")));
    assert_eq!(code_info(" bash "), ("bash", None));
    // O link de arquivo fica marcado no texto montado, com o caminho sem a linha.
    let (_, links) = inline_job(
        "veja `src/app.rs:10` e `self.x`",
        &theme::DARK,
        14.0,
        Color32::BLACK,
    );
    assert_eq!(links, vec![(5..18, format!("{FILE_LINK}src/app.rs"))]);
    let (_, md_links) = inline_job(
        "veja [relatório](file:///Users/a/Craft%20Anything/doc.md#L1-L5)",
        &theme::DARK,
        14.0,
        Color32::BLACK,
    );
    assert_eq!(
        md_links,
        vec![(5..14, format!("{FILE_LINK}/Users/a/Craft Anything/doc.md"))]
    );
}

#[test]
fn same_steps_in_a_row_group_and_searches_count_their_hits() {
    let tool = |name: &str, err: bool, out: Option<&str>| Msg::Tool {
        id: "1".into(),
        name: name.into(),
        input: "{}".into(),
        output: out.map(String::from),
        is_error: err,
        started_ms: 1,
        ended_ms: 2,
    };
    let ok = |name: &str| tool(name, false, Some("ok"));
    let thought = Msg::Thinking {
        text: "hm".into(),
        at_ms: 1,
    };
    // Dois passos iguais já agrupam; erro, raciocínio e tarefas ficam de fora.
    let runs = vec![
        ok("Bash"),
        ok("Bash"),
        thought,
        ok("Bash"),
        tool("Bash", true, Some("x")),
        ok("TodoWrite"),
        ok("TodoWrite"),
    ];
    assert_eq!(
        smart_step_groups(&runs, &[false; 7], |_, _, _| None),
        vec![(0, SmartGroup::Homogeneous { len: 2 })]
    );
    assert_eq!(run_noun("Leu", 6), "6 arquivos");
    assert_eq!(run_noun("Rodou", 1), "1 comando");
    assert_eq!(run_noun("Web", 3), "3 vezes");
    assert_eq!(
        search_hits("[src/a.rs]\n3: x\n4- contexto\n9: y\n[src/b.rs]\n1: z"),
        Some(3)
    );
    assert_eq!(search_hits("[pattern 1] 12: x\n[pattern 2] 3: y"), Some(2));
    assert_eq!(search_hits("[no matches after full scan]"), Some(0));
    assert_eq!(
        search_hits("src/a.rs\nsrc/b.rs\n[skipped: node_modules]"),
        Some(2),
        "lista de arquivos"
    );
    assert_eq!(search_hits("  \n"), None);
    let mut tail = Vec::new();
    for l in ["a", "a", " ", "b", "c", "d"] {
        push_tail(&mut tail, l);
    }
    assert_eq!(
        tail,
        ["b", "c", "d"],
        "até 3, sem repetir e sem linha vazia"
    );
    let out: String = (1..=50).map(|n| format!("l{n}\n")).collect();
    let ask = fix_request_text("cargo test…", &out);
    assert!(
        ask.starts_with("O passo `cargo test` falhou:\n```\nl11\n") && ask.contains("l50\n```\n"),
        "{ask}"
    );
}

#[test]
fn errors_get_the_action_their_kind_needs() {
    assert_eq!(
        error_kind("provider error: 401 Unauthorized"),
        ErrorKind::Login
    );
    assert_eq!(error_kind("xAI não está conectado"), ErrorKind::Login);
    assert_eq!(
        error_kind("HTTP 429: rate limit, retry after 30"),
        ErrorKind::Limit(30)
    );
    assert_eq!(
        error_kind("Too Many Requests. Try again in 12s"),
        ErrorKind::Limit(12)
    );
    assert_eq!(
        error_kind("overloaded"),
        ErrorKind::Limit(20),
        "sem tempo, 20 s"
    );
    assert_eq!(
        error_kind("429 retry after 500ms"),
        ErrorKind::Limit(20),
        "milissegundo não é segundo"
    );
    assert_eq!(
        error_kind("429 retry after 9999"),
        ErrorKind::Limit(300),
        "até 5 min"
    );
    assert_eq!(
        error_kind("prompt is too long: 210000 tokens"),
        ErrorKind::Context
    );
    assert_eq!(
        error_kind("falha na linha 1401"),
        ErrorKind::Other,
        "401 dentro de outro número"
    );
    assert_eq!(error_kind("connection reset"), ErrorKind::Other);
    let report = error_report(" caiu \n", "GPT-5.6 Sol", 0, 0, 0);
    assert!(
        report.starts_with("Erro no Slim Desktop ")
            && report.contains("\n\ncaiu\n")
            && report.ends_with("Modelo: GPT-5.6 Sol"),
        "{report}"
    );
    assert!(!error_report("x", "", 0, 0, 0).contains("Modelo"));
}

#[test]
fn new_messages_start_where_the_person_stopped_and_long_replies_fold() {
    let user = || Msg::User {
        text: "oi".into(),
        at_ms: 1,
        model: String::new(),
    };
    let said = || Msg::Assistant { text: "ok".into() };
    let step = || Msg::Tool {
        id: "1".into(),
        name: "Read".into(),
        input: "{}".into(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 1,
        ended_ms: 2,
    };
    let msgs = vec![user(), step(), step(), step(), said()];
    assert!(
        starts_new(&msgs, 1, 2),
        "o bloco de passos onde a novidade cai"
    );
    assert!(!starts_new(&msgs, 0, 2), "o pedido antes dele não");
    assert!(starts_new(&msgs, 4, 4) && starts_new(&msgs, 4, 2));
    assert!(
        !starts_new(&msgs, 1, 4),
        "a resposta depois do bloco não está nele"
    );
    let blocks = |n: usize, heads: &[usize]| {
        (0..n)
            .map(|k| {
                if heads.contains(&k) {
                    MdBlock::Heading {
                        level: 2,
                        text: "t".into(),
                    }
                } else {
                    MdBlock::Para("p".into())
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fold_cut(&blocks(30, &[0, 3, 9])),
        3,
        "antes do segundo título"
    );
    assert_eq!(fold_cut(&blocks(30, &[])), 6);
    assert_eq!(fold_cut(&blocks(30, &[0, 20])), 6, "no máximo 6 blocos");
    assert_eq!(fold_cut(&blocks(2, &[])), 2);
    assert!(long_reply("x", &blocks(25, &[])) && !long_reply("x", &blocks(24, &[])));
    assert!(long_reply(&"l\n".repeat(61), &[]));
}

#[test]
fn animations_ease_out_and_finish() {
    let ctx = egui::Context::default();
    let at = |t: f64| {
        let mut out = 0.0;
        let mut full = ctx.run_ui(
            egui::RawInput {
                time: Some(t),
                ..Default::default()
            },
            |ui| out = anim_progress(ui.ctx(), 1.0, 0.2),
        );
        full.textures_delta.clear();
        out
    };
    assert_eq!(at(0.5), 0.0, "antes de começar");
    let mid = at(1.1);
    assert!(
        mid > 0.5 && mid < 1.0,
        "desacelera: na metade do tempo já passou da metade ({mid})"
    );
    assert_eq!(at(1.2), 1.0);
    assert_eq!(at(9.0), 1.0);
}

#[test]
fn markdown_leaves_no_space_after_the_last_block() {
    let ctx = egui::Context::default();
    // A altura do markdown e a do mesmo texto como um parágrafo solto, sem o ritmo de blocos.
    let measure = |text: &str| {
        let blocks = md_blocks(text);
        let (mut md, mut bare, mut gap) = (0.0, 0.0, 0.0);
        let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(400.0);
            gap = ui.spacing().item_spacing.y;
            md = ui
                .scope(|ui| markdown_lite_blocks(ui, &blocks, &theme::DARK))
                .response
                .rect
                .height();
            bare = ui
                .scope(|ui| md_text(ui, text, &theme::DARK, theme::DARK.ink))
                .response
                .rect
                .height();
        });
        full.textures_delta.clear();
        (md, bare, gap)
    };
    let (one, bare_one, gap) = measure("um");
    assert!(one > 0.0);
    assert_eq!(one, bare_one, "um parágrafo só: nada embaixo dele");
    let (two, _, _) = measure("um\n\ndois");
    let (_, bare_two, _) = measure("dois");
    // Entre parágrafos continua o espaço entre itens mais o vão de bloco da densidade padrão.
    assert!(
        (two - (bare_one + gap + theme::CHAT_COMFY.md_block_gap + bare_two)).abs() < 0.5,
        "um: {one}, dois: {bare_two}, juntos: {two}"
    );
}

#[test]
fn every_icon_name_has_a_glyph() {
    for g in [
        "＋", "✎", "⌕", "⚙", "☀", "☾", "◐", "⏱", "⋯", "▯", "◫", "▣", "💻", "⌄", "⌃", "›", "📄",
        "✏", ">_", "🌐", "◇", "☑", "•", "ⓘ", "☰", "A–Z", "↑", "📁", "📂", "↻", "←",
    ] {
        assert!(lucide(g).is_some(), "{g}");
    }
    for name in [
        "Bash",
        "Read",
        "Edit",
        "Grep",
        "WebFetch",
        "Task",
        "TodoWrite",
    ] {
        assert!(lucide(tool_icon(name).0).is_some(), "{name}");
    }
}

#[test]
fn every_icon_button_glyph_has_a_drawing() {
    // Sem desenho, o botão vira um ponto (a reserva do `paint_glyph`): stage, unstage, descartar,
    // hunk seguinte/anterior e novo terminal.
    for g in ["+", "−", "↩", "↓", "↑"] {
        assert!(is_vector_icon(g) || lucide(g).is_some(), "{g}");
    }
}

#[test]
fn chevron_turns_from_right_to_down() {
    let c = egui::pos2(10.0, 10.0);
    let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 1e-4;
    // Fechado: ponta para a direita. Aberto: ponta para baixo. Fora de 0..1 fica preso nas pontas.
    assert!(near(chevron_points(c, 0.0)[1], egui::pos2(11.75, 10.0)));
    assert!(near(chevron_points(c, 1.0)[1], egui::pos2(10.0, 11.75)));
    assert_eq!(chevron_points(c, -3.0), chevron_points(c, 0.0));
    assert_eq!(chevron_points(c, 9.0), chevron_points(c, 1.0));
}

#[test]
fn button_colors_follow_hover_press_and_selection() {
    let p = theme::DARK;
    let primary = Btn::new("x", Kind::Primary);
    assert_eq!(primary.colors(&p, 0.0, false).0, p.ink);
    assert_ne!(
        primary.colors(&p, 1.0, false).0,
        p.ink,
        "muda ao passar o mouse"
    );
    assert_ne!(
        primary.colors(&p, 1.0, true).0,
        primary.colors(&p, 1.0, false).0,
        "muda ao pressionar"
    );
    let tab = Btn::new("x", Kind::Secondary);
    assert_eq!(tab.colors(&p, 0.0, false).0.a(), 0, "sem fundo em repouso");
    assert_eq!(
        tab.selected(true).colors(&p, 0.0, false),
        (p.highlight, p.border, p.ink)
    );
    assert_eq!(
        Btn::new("x", Kind::Ghost).colors(&p, 1.0, false).1,
        Color32::TRANSPARENT,
        "ghost não tem contorno"
    );
    assert!(
        tab.colors(&p, 1.0, false).0.a() > p.hover.a(),
        "o mouse deixa um fundo mais forte que o das linhas"
    );
}

#[test]
fn settings_controls_light_up_when_chosen_or_hovered() {
    for p in [theme::LIGHT, theme::DARK] {
        // Interruptor: neutro desligado, a cor de destaque ligado; o mouse muda os dois.
        assert_eq!(switch_track(&p, 1.0, 0.0), p.accent);
        assert_ne!(switch_track(&p, 0.0, 0.0), p.accent);
        assert_ne!(
            switch_track(&p, 0.0, 1.0),
            switch_track(&p, 0.0, 0.0),
            "desligado responde ao mouse"
        );
        assert_ne!(
            switch_track(&p, 1.0, 1.0),
            p.accent,
            "ligado responde ao mouse"
        );
        // Segmentado: a opção sob o mouse ganha fundo; pressionada, um fundo mais forte.
        assert_eq!(seg_ghost(&p, 0.0, false).a(), 0, "sem mouse, sem fundo");
        assert!(seg_ghost(&p, 1.0, false).a() > 0);
        assert!(seg_ghost(&p, 0.0, true).a() > seg_ghost(&p, 1.0, false).a());
        // Ícone: aceso na escolhida, sem cor de destaque; o mouse acende os outros.
        assert_eq!(seg_icon_color(&p, true, 0.0), p.ink);
        assert_ne!(
            seg_icon_color(&p, false, 0.0),
            seg_icon_color(&p, false, 1.0),
            "o mouse acende o ícone"
        );
        // A peça elevada fica um degrau acima do fundo de seleção comum.
        assert_ne!(theme::raised_fill(&p), p.highlight);
    }
}

/// Contexto do egui sem janela, com as fontes e o tema do app.
pub(super) fn headless() -> egui::Context {
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    theme::apply(&ctx, &theme::DARK);
    ctx
}

pub(super) fn input(time: f64, events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1360.0, 860.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    }
}

#[test]
fn activity_says_what_the_agent_is_doing_now() {
    let tool = |name: &str, input: &str, output: Option<&str>| Msg::Tool {
        id: "1".into(),
        name: name.into(),
        input: input.into(),
        output: output.map(Into::into),
        is_error: false,
        started_ms: 1,
        ended_ms: 0,
    };
    let user = Msg::User {
        text: "x".into(),
        at_ms: 0,
        model: String::new(),
    };
    assert_eq!(
        activity_label(&[
            user.clone(),
            tool("Edit", r#"{"file_path":"/repo/src/app.rs"}"#, None)
        ])
        .as_deref(),
        Some("Editando app.rs")
    );
    assert_eq!(
        activity_label(&[tool("Bash", r#"{"command":"cargo test --release"}"#, None)]).as_deref(),
        Some("Rodando cargo test --release")
    );
    assert_eq!(
        activity_label(&[tool("mcp__x__y", "", None)]).as_deref(),
        Some("mcp__x__y")
    );
    assert_eq!(
        activity_label(&[Msg::Thinking {
            text: "hm".into(),
            at_ms: 0
        }])
        .as_deref(),
        Some("Pensando")
    );
    assert_eq!(
        activity_label(&[Msg::Assistant {
            text: "Pronto".into()
        }])
        .as_deref(),
        Some("Escrevendo a resposta")
    );
    assert_eq!(
        activity_label(&[tool("Read", "{}", Some("ok"))]),
        None,
        "passo terminado não é andamento"
    );
    assert_eq!(activity_label(&[user]), None);
    assert_eq!(running_verb("Leu"), "Lendo");
    assert_eq!(running_verb("Subagente"), "Subagente");
    assert_eq!(lower_first("Editando app.rs"), "editando app.rs");
    assert_eq!(lower_first(""), "");
}

#[test]
fn reply_actions_shrink_before_they_cover_the_status() {
    assert_eq!(ActionsFit::of(600.0), ActionsFit::Timed);
    assert_eq!(ActionsFit::of(400.0), ActionsFit::Timed);
    assert_eq!(
        ActionsFit::of(399.0),
        ActionsFit::Labeled,
        "sem lugar para a hora"
    );
    assert_eq!(ActionsFit::of(250.0), ActionsFit::Labeled);
    assert_eq!(
        ActionsFit::of(249.0),
        ActionsFit::Icons,
        "sem lugar para os rótulos"
    );
    assert_eq!(ActionsFit::of(52.0), ActionsFit::Icons);
    assert_eq!(ActionsFit::of(51.0), ActionsFit::None, "linha própria");
    assert_eq!(ActionsFit::of(0.0), ActionsFit::None);
    assert!(ActionsFit::Icons < ActionsFit::Labeled && ActionsFit::Labeled < ActionsFit::Timed);
}

#[test]
fn done_line_keeps_only_what_the_header_does_not_say() {
    assert_eq!(done_label("Concluído: 48 s, 9 passos", true), "Concluído");
    assert_eq!(
        done_label("Concluído: 48 s, 9 passos, US$ 0,0123", true),
        "Concluído: US$ 0,0123"
    );
    assert_eq!(
        done_label("Concluído: 48 s, 9 passos", false),
        "Concluído: 48 s, 9 passos",
        "sem passos, o resumo fica"
    );
    assert_eq!(done_label("Concluído", true), "Concluído");
    assert_eq!(done_label("O agente terminou.", true), "O agente terminou.");
    assert_eq!(plural(1, "passo", "passos"), "1 passo");
    assert_eq!(plural(0, "passo", "passos"), "0 passos");
}

#[test]
fn edits_count_lines_and_files() {
    let edit = r#"{"file_path":"src/a.rs","old_string":"a\nb","new_string":"a\nb\nc"}"#;
    assert_eq!(edit_stats("Edit", edit), Some((3, 2)));
    assert_eq!(
        edit_stats("Write", r#"{"file_path":"b.rs","content":"1\n2\n3\n4\n"}"#),
        Some((4, 0))
    );
    let multi = r#"{"file_path":"c.rs","edits":[{"old_string":"x","new_string":"y\nz"},{"old_string":"","new_string":"w"}]}"#;
    assert_eq!(edit_stats("MultiEdit", multi), Some((3, 1)));
    let patch = "*** Begin Patch\n*** Update File: src/m.rs\n@@\n-old\n+new\n+more\n*** End Patch";
    assert_eq!(
        edit_stats(
            "apply_patch",
            &serde_json::json!({ "input": patch }).to_string()
        ),
        Some((2, 1))
    );
    assert_eq!(edit_stats("Read", edit), None, "só passos de edição");
    assert_eq!(edit_stats("Edit", "{}"), None);
    assert_eq!(edited_files("Edit", edit), vec!["src/a.rs".to_string()]);
    assert_eq!(
        edited_files(
            "apply_patch",
            &serde_json::json!({ "input": patch }).to_string()
        ),
        vec!["src/m.rs".to_string()]
    );
    assert_eq!(
        edited_files("Edição", "update src/a.rs\nadd src/b.rs"),
        vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
    );
    assert!(edited_files("Bash", edit).is_empty());
}

#[test]
fn todo_lists_from_claude_and_codex() {
    let claude = r#"{"todos":[{"content":"Ler","status":"completed"},{"content":"Editar","status":"in_progress"},{"content":"Testar","status":"pending"}]}"#;
    assert_eq!(
        todo_items("TodoWrite", claude),
        Some(vec![
            ("Ler".to_string(), TodoState::Done),
            ("Editar".to_string(), TodoState::Doing),
            ("Testar".to_string(), TodoState::Todo)
        ])
    );
    let codex = r#"{"plan":[{"step":"Ler","status":"completed"}]}"#;
    assert_eq!(
        todo_items("update_plan", codex),
        Some(vec![("Ler".to_string(), TodoState::Done)])
    );
    assert_eq!(todo_items("TodoWrite", r#"{"todos":[]}"#), None);
    assert_eq!(todo_items("TodoWrite", "não é json"), None);
    assert_eq!(todo_items("Edit", claude), None);
}

#[test]
fn todo_lists_drop_cancelled_items_and_read_other_agents() {
    let open = r#"{"todos":[{"content":"Ler","status":"completed"},{"content":"Velho","status":"cancelled"},{"content":"Editar","status":"pending"}]}"#;
    assert_eq!(
        todo_items("todowrite", open),
        Some(vec![
            ("Ler".to_string(), TodoState::Done),
            ("Editar".to_string(), TodoState::Todo)
        ])
    );
    let gemini = r#"{"todos":[{"description":"Testar","status":"in_progress"}]}"#;
    assert_eq!(
        todo_items("write_todos", gemini),
        Some(vec![("Testar".to_string(), TodoState::Doing)])
    );
    assert_eq!(
        todo_items(
            "TodoWrite",
            r#"{"todos":[{"content":"x","status":"cancelled"}]}"#
        ),
        None,
        "só cancelados: sem plano"
    );
}

#[test]
fn the_fixed_plan_is_the_latest_list_since_your_last_message() {
    let mut store = Store::default();
    let pid = store.add_project("p", "/tmp".into(), AgentKind::Slim, Autonomy::ReadOnly);
    let sid = store.add_session(pid);
    let mut app = App::new(store, None, None);
    let todo = |id: &str, state: &str| Msg::Tool {
        id: id.into(),
        name: "TodoWrite".into(),
        input: format!(
            r#"{{"todos":[{{"content":"Ler","status":"completed"}},{{"content":"{id}","status":"{state}"}}]}}"#
        ),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 0,
        ended_ms: 0,
    };
    let user = Msg::User {
        text: "oi".into(),
        at_ms: 0,
        model: String::new(),
    };
    let set = |app: &mut App, msgs: Vec<Msg>| app.store.session_mut(sid).unwrap().messages = msgs;
    assert_eq!(app.current_plan(sid), None, "sem mensagens");
    set(
        &mut app,
        vec![
            user.clone(),
            todo("a", "in_progress"),
            Msg::Assistant { text: "…".into() },
            todo("b", "pending"),
        ],
    );
    assert_eq!(
        app.current_plan(sid).unwrap()[1],
        ("b".to_string(), TodoState::Todo),
        "a versão mais nova"
    );
    set(
        &mut app,
        vec![user.clone(), todo("a", "in_progress"), user.clone()],
    );
    assert_eq!(
        app.current_plan(sid),
        None,
        "o plano de antes da sua mensagem não volta"
    );
    set(&mut app, vec![user.clone(), todo("cc", "in_progress")]);
    assert_eq!(
        app.current_plan(sid).unwrap()[1].0,
        "cc",
        "mesmo índice, entrada nova: lê de novo"
    );
    assert_eq!(app.current_plan(sid + 1), None, "sessão que não existe");
}

#[test]
fn reply_reveals_at_a_steady_pace_and_catches_up() {
    assert_eq!(
        reveal_step(0.0, 1000, 0.02),
        720.0,
        "atraso grande: alcança rápido"
    );
    assert_eq!(
        reveal_step(0.0, 100, 0.1),
        100.0,
        "atraso moderado chega inteiro em 0,1 s"
    );
    assert!(
        (stream_fade_opacity(0.0) - STREAM_FADE_FLOOR).abs() < 1e-6,
        "primeiro quadro já é legível"
    );
    assert!((stream_fade_opacity(1.0) - 1.0).abs() < 1e-6);
    assert_eq!(initial_reveal_step(0), 0.0);
    assert_eq!(initial_reveal_step(2), 2.0);
    assert!(
        initial_reveal_step(20) >= 4.0,
        "primeiro quadro já mostra letras sem esperar o próximo"
    );
    // Resposta de 2.000 letras que chega inteira: à vista em menos de 0,5 s a 60 quadros/s.
    let (mut shown, mut t) = (0.0, 0.0);
    while shown < 2000.0 {
        shown = reveal_step(shown, 2000, 1.0 / 60.0);
        t += 1.0 / 60.0;
    }
    assert!(t < 0.8, "{t}");
    assert_eq!(
        reveal_step(98.0, 100, 0.1),
        100.0,
        "nunca passa do texto que chegou"
    );
    assert!(
        (reveal_step(0.0, 4, 0.01) - REVEAL_MIN_CPS * 0.01).abs() < 1e-4,
        "atraso pequeno: o ritmo mínimo"
    );
    assert_eq!(reveal_step(120.0, 100, 0.1), 100.0);
    assert_eq!(
        reveal_step(5.0, 100, -1.0),
        5.0,
        "relógio para trás não volta letras"
    );
    assert_eq!(sanitize_streaming_tail("Veja:\n``"), "Veja:\n");
    assert_eq!(sanitize_streaming_tail("Veja:\n```"), "Veja:\n```");
    assert_eq!(sanitize_streaming_tail("Use `x`"), "Use `x`");
    assert_eq!(sanitize_streaming_tail("`"), "");
    assert_eq!(
        md_blocks("Texto\n```rust"),
        vec![
            MdBlock::Para("Texto".into()),
            MdBlock::Code {
                lang: "rust".into(),
                text: String::new()
            }
        ]
    );
}

#[test]
fn stable_md_split_respects_code_fences_and_matches_full_parse() {
    let open_fence = "Intro\n\n```rust\nfn main() {\n\n    println!(\"hi\");\n";
    let split = find_stable_md_split(open_fence);
    assert_eq!(
        &open_fence[..split],
        "Intro\n\n",
        "nunca corta dentro de bloco de código aberto"
    );
    assert_eq!(
        &open_fence[split..],
        "```rust\nfn main() {\n\n    println!(\"hi\");\n"
    );

    let full = "# Título\n\nParágrafo 1\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n- item 1\n- item 2\n\nFim";
    let split = find_stable_md_split(full);
    assert!(split > 0 && split < full.len());
    let mut combined = md_blocks(&full[..split]);
    combined.extend(md_blocks(&full[split..]));
    assert_eq!(
        combined,
        md_blocks(full),
        "parse incremental coincide com o parse inteiro"
    );

    // A releitura a partir do último corte estável dá o mesmo corte da varredura completa
    // em todo prefixo do streaming, inclusive com cercas abertas e linhas em branco dentro delas.
    let mut stable = 0usize;
    for end in (0..=full.len()).filter(|&e| full.is_char_boundary(e)) {
        let body = &full[..end];
        let split = find_stable_md_split_from(body, stable);
        assert_eq!(split, find_stable_md_split(body), "prefixo de {end} bytes");
        stable = split;
    }
}

#[test]
fn eased_values_slow_down_and_reduced_motion_jumps() {
    let ctx = headless();
    let id = Id::unique("ease-test");
    let at = |t: f64, target: f32, reduce: bool| {
        let mut v = f32::NAN;
        ctx.run_ui(input(t, vec![]), |ui| {
            ui.data_mut(|d| d.insert_temp(reduce_motion_id(), reduce));
            v = ease_to(ui.ctx(), id, target, 0.2);
        })
        .textures_delta
        .clear();
        v
    };
    assert_eq!(at(0.0, 0.0, false), 0.0, "o primeiro valor já é o alvo");
    assert_eq!(
        at(1.0, 100.0, false),
        0.0,
        "o movimento começa de onde estava"
    );
    let mid = at(1.1, 100.0, false);
    assert!(
        (mid - 87.5).abs() < 0.5,
        "na metade do tempo, 87,5% do caminho (cubic-out): {mid}"
    );
    assert_eq!(at(1.5, 100.0, false), 100.0);
    assert_eq!(
        at(2.0, 0.0, true),
        0.0,
        "com animações reduzidas vai direto"
    );
    ctx.run_ui(input(3.0, vec![]), |ui| {
        ui.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
        assert_eq!(motion(ui.ctx(), 0.18), 0.0);
        ui.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
        assert_eq!(motion(ui.ctx(), 0.18), 0.18);
    })
    .textures_delta
    .clear();
}

#[test]
fn segments_fit_their_text_and_a_switch_reports_its_click() {
    let ctx = headless();
    let items = [("a", None), ("Mais recentes", None)];
    let mut w = 0.0;
    ctx.run_ui(input(0.0, vec![]), |ui| {
        let c = seg_contents(ui, &items);
        w = seg_fit_width(ui, &items);
        assert!(
            (w - (c[0] + c[1] + 4.0 * SEG_PAD + 2.0 * SEG_INSET)).abs() <= 1.0,
            "{w} {c:?}"
        );
        assert!(c[1] > 3.0 * c[0]);
    })
    .textures_delta
    .clear();
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let run = |at: egui::Pos2, show: &mut dyn FnMut(&mut Ui) -> bool| {
        let ctx = headless();
        let mut hit = false;
        for (k, events) in [
            vec![egui::Event::PointerMoved(at)],
            vec![press(at, true)],
            vec![press(at, false)],
            vec![],
        ]
        .into_iter()
        .enumerate()
        {
            ctx.run_ui(input(k as f64 * 0.03, events), |ui| hit |= show(ui))
                .textures_delta
                .clear();
        }
        hit
    };
    // O segmento do texto curto é estreito: 60 px já cai no segundo.
    let mut second =
        |ui: &mut Ui| segmented(ui, &theme::DARK, Id::unique("fit"), w, &items, 0) == Some(1);
    assert!(run(egui::pos2(60.0, 18.0), &mut second));
    let mut toggled = |ui: &mut Ui| switch(ui, &theme::DARK, false, "teste").clicked();
    assert!(run(egui::pos2(18.0, 10.0), &mut toggled));
    assert!(
        !run(egui::pos2(80.0, 10.0), &mut toggled),
        "fora do interruptor não liga"
    );
}

#[test]
fn settings_tabs_follow_command_numbers_and_arrows() {
    let ctx = headless();
    let mut app = App::new(Store::default(), None, None);
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
        ctx.run_ui(input(t, events), |ui| {
            app.settings_ui(ui);
        })
        .textures_delta
        .clear();
    };
    frame(
        &mut app,
        0.0,
        vec![key(Key::Num3, egui::Modifiers::COMMAND)],
    );
    assert!(app.dlg.settings_tab == SettingsTab::Providers);
    frame(
        &mut app,
        0.05,
        vec![key(Key::Num4, egui::Modifiers::COMMAND)],
    );
    assert!(app.dlg.settings_tab == SettingsTab::Mcp);
    frame(
        &mut app,
        0.1,
        vec![key(Key::Num7, egui::Modifiers::COMMAND)],
    );
    assert!(app.dlg.settings_tab == SettingsTab::About);
    frame(
        &mut app,
        0.2,
        vec![key(Key::Num1, egui::Modifiers::COMMAND)],
    );
    assert!(app.dlg.settings_tab == SettingsTab::General);
    // Tab leva o foco à primeira aba da coluna; ↓ e ↑ andam por ela e abrem a aba.
    frame(&mut app, 0.3, vec![key(Key::Tab, egui::Modifiers::NONE)]);
    frame(&mut app, 0.4, vec![]);
    frame(
        &mut app,
        0.5,
        vec![key(Key::ArrowDown, egui::Modifiers::NONE)],
    );
    assert!(app.dlg.settings_tab == SettingsTab::Backdrop);
    frame(
        &mut app,
        0.6,
        vec![key(Key::ArrowUp, egui::Modifiers::NONE)],
    );
    frame(
        &mut app,
        0.7,
        vec![key(Key::ArrowUp, egui::Modifiers::NONE)],
    );
    assert!(
        app.dlg.settings_tab == SettingsTab::General,
        "não passa da primeira"
    );
}

#[test]
fn segmented_reports_only_a_click_on_another_option() {
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    // Trilha de 300 px a partir da borda: três segmentos de ~98 px.
    let click = |x: f32| {
        let ctx = headless();
        let at = egui::pos2(x, 20.0);
        let mut got = None;
        for (k, events) in [
            vec![egui::Event::PointerMoved(at)],
            vec![press(at, true)],
            vec![press(at, false)],
            vec![],
        ]
        .into_iter()
        .enumerate()
        {
            let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
                got = got.or(segmented(
                    ui,
                    &theme::DARK,
                    Id::unique(("seg", x as i32)),
                    300.0,
                    &[("a", None), ("b", Some(("eye", Color32::RED))), ("c", None)],
                    0,
                ));
            });
            out.textures_delta.clear();
        }
        got
    };
    assert_eq!(click(160.0), Some(1));
    assert_eq!(click(280.0), Some(2));
    assert_eq!(
        click(40.0),
        None,
        "a opção já escolhida não dispara de novo"
    );
}

#[test]
fn full_access_reads_as_a_choice_not_an_alert() {
    // Acesso total é uma escolha, não um alerta: cadeado aberto na cor do texto.
    assert_eq!(
        mode_icon(Autonomy::Full, &theme::DARK),
        ("lock-open", theme::DARK.text2)
    );
    assert_eq!(
        mode_icon(Autonomy::Code, &theme::DARK),
        ("code", theme::DARK.text2)
    );
}

#[test]
fn list_nav_moves_clamps_and_activates_only_with_a_cursor() {
    let mut nav = ListNav::default();
    let frame = |nav: &mut ListNav, rows: usize, up, down, enter| {
        nav.begin(up, down, enter);
        (0..rows).map(|_| nav.row().1).collect::<Vec<bool>>()
    };
    // Primeiro quadro: ainda sem contagem, as setas não fazem nada e Enter não escolhe.
    assert_eq!(frame(&mut nav, 3, false, true, true), vec![false; 3]);
    assert!(!nav.activate);
    assert_eq!(
        frame(&mut nav, 3, false, true, false),
        vec![true, false, false]
    );
    assert_eq!(
        frame(&mut nav, 3, false, true, false),
        vec![false, true, false]
    );
    assert!(nav.moved);
    frame(&mut nav, 3, false, true, false);
    assert_eq!(
        frame(&mut nav, 3, false, true, true),
        vec![false, false, true],
        "para no fim"
    );
    assert!(nav.activate);
    assert_eq!(
        frame(&mut nav, 3, true, false, false),
        vec![false, true, false]
    );
    // A lista encolheu (grupo fechado): o cursor volta para a última linha que existe.
    frame(&mut nav, 1, false, false, false);
    assert_eq!(frame(&mut nav, 1, false, false, false), vec![true]);
    frame(&mut nav, 0, false, false, false);
    frame(&mut nav, 0, false, false, true);
    assert_eq!(nav.cursor, None);
    assert!(!nav.activate);
}

#[test]
fn attachments_go_first_as_at_paths_and_mode_cycles_per_agent() {
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        PathBuf::from("/tmp/proj"),
        AgentKind::Mock,
        Autonomy::ReadOnly,
    );
    let mut app = App::new(st, None, None);
    app.composer = "  revise isto  ".into();
    app.attach_paths(
        pid,
        [
            PathBuf::from("/tmp/proj/src/a.rs"),
            PathBuf::from("/outro/b.txt"),
            PathBuf::from("/tmp/proj/src/a.rs"),
        ],
    );
    assert_eq!(
        app.comp.attachments,
        vec!["src/a.rs".to_string(), "/outro/b.txt".to_string()],
        "relativo ao projeto e sem repetir"
    );
    assert_eq!(app.message_text(), "@src/a.rs @/outro/b.txt revise isto");
    app.composer.clear();
    assert_eq!(
        app.message_text(),
        "@src/a.rs @/outro/b.txt",
        "só anexos também envia"
    );
    app.comp.attachments.clear();
    assert_eq!(app.message_text(), "");
    let modes = |app: &mut App| {
        (0..3)
            .map(|_| {
                app.cycle_autonomy(None, pid);
                let pr = app.store.project(pid).unwrap();
                pr.autonomy.shown_for(pr.agent)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        modes(&mut app),
        vec![Autonomy::Edit, Autonomy::Full, Autonomy::ReadOnly]
    );
    app.store.project_mut(pid).unwrap().agent = AgentKind::Slim;
    assert_eq!(
        modes(&mut app),
        vec![Autonomy::Plan, Autonomy::Code, Autonomy::Full],
        "o Slim não tem \"Editar\" e tem os modos Plan e Code, na ordem do ⇧Tab do terminal"
    );
    assert_eq!(
        modes(&mut app),
        vec![Autonomy::ReadOnly, Autonomy::Plan, Autonomy::Code]
    );
}

#[test]
fn clicking_the_model_chip_opens_the_list_without_locking_the_context() {
    // `ui.input` dentro de `ui.data_mut` (a hora em que o menu abriu) travava o app inteiro
    // no clique; no debug o egui acusa a trava em 10 s e o teste falha.
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        PathBuf::from("/tmp/proj"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let mut app = App::new(st, None, None);
    app.accounts = crate::accounts::Accounts::demo("");
    app.model_menu.more = true;
    let ctx = headless();
    let at = egui::pos2(20.0, 12.0);
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let frames = [
        vec![],
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ];
    for (k, events) in frames.into_iter().enumerate() {
        let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| app.model_chip(ui, pid));
        out.textures_delta.clear();
    }
    assert!(
        !app.model_menu.more,
        "o clique abriu a lista (e zerou o \"mais modelos\")"
    );
}

#[test]
fn mode_hints_fit_the_menu() {
    let modes = [
        Autonomy::ReadOnly,
        Autonomy::Edit,
        Autonomy::Full,
        Autonomy::Plan,
        Autonomy::Code,
    ]
    .map(Autonomy::hint);
    for desc in modes.into_iter().chain([SWARM_HERE, SWARM_NEW]) {
        assert!(
            desc.chars().count() <= MENU_DESC_MAX,
            "não cabe numa linha do menu: {desc}"
        );
    }
}

#[test]
fn model_chip_shows_full_names() {
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        PathBuf::from("/tmp/proj"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let mut app = App::new(st, None, None);
    let detail = |app: &App| app.model_detail(app.store.project(pid).unwrap());
    assert_eq!(
        detail(&app),
        "",
        "sem provedor nem modelo: só o nome do agente"
    );
    app.store.project_mut(pid).unwrap().model = "claude-x-1".into();
    assert_eq!(
        detail(&app),
        "claude-x-1",
        "id desconhecido aparece como foi digitado"
    );
    app.accounts = crate::accounts::Accounts::demo("");
    let pr = app.store.project_mut(pid).unwrap();
    pr.agent = AgentKind::Slim;
    pr.model = String::new();
    assert_eq!(
        detail(&app),
        "GPT-5.6 Sol",
        "padrão do Slim: o nome do modelo padrão do provedor"
    );
    app.store.project_mut(pid).unwrap().model = "gpt-5.6-luna".into();
    assert_eq!(detail(&app), "GPT-5.6 Luna");
    assert_eq!(
        app.effort_levels(app.store.project(pid).unwrap()),
        vec!["low", "medium", "high", "xhigh", "max"],
        "níveis do modelo, não todos os do Slim"
    );
    // Modelo de um provedor conectado que não está em uso: o nome vem da lista dele.
    let pr = app.store.project_mut(pid).unwrap();
    pr.provider = "anthropic".into();
    pr.model = "claude-opus-5-5".into();
    assert_eq!(detail(&app), "Claude Opus 5.5");
    assert_eq!(
        app.effort_levels(app.store.project(pid).unwrap()),
        vec!["low", "medium", "high", "xhigh", "max"],
        "Claude: os níveis da geração, sem o Ultra que a Anthropic recusa"
    );
    app.store.project_mut(pid).unwrap().model.clear();
    assert_eq!(
        detail(&app),
        "Anthropic",
        "padrão de outro provedor: só o nome dele"
    );
    app.store.project_mut(pid).unwrap().provider = "nao-existe".into();
    assert_eq!(
        detail(&app),
        "GPT-5.6 Sol",
        "provedor desconhecido: vale o que está em uso"
    );
}

#[test]
fn a_model_from_a_disconnected_provider_does_not_run_on_another_one() {
    let (mut app, pid, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.accounts = crate::accounts::Accounts::demo("");
    let pr = app.store.project_mut(pid).unwrap();
    pr.provider = "xai".into();
    pr.model = "grok-4.5".into();
    app.start_run(sid, "oi".into());
    assert!(app.runs.is_empty(), "nada roda no provedor errado");
    let last = app.store.session(sid).unwrap().messages.last().cloned();
    assert!(
        matches!(&last, Some(Msg::Status { text, is_error: true, .. }) if text.contains("xAI") && text.contains("não está conectado")),
        "{last:?}"
    );
    assert_eq!(
        app.accounts.active,
        Some(slim_tui::api::LoginProvider::OpenAiCodex),
        "o provedor em uso não muda"
    );
}

#[test]
fn button_clicks_and_hover_fades_in() {
    let ctx = headless();
    let at = egui::pos2(30.0, 20.0);
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut clicks = 0;
    let mut hover = Vec::new();
    let frames = [
        vec![],
        vec![egui::Event::PointerMoved(at)],
        vec![],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ];
    for (k, events) in frames.into_iter().enumerate() {
        let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
            let r = Btn::new("Salvar", Kind::Primary).show(ui, &theme::DARK);
            clicks += r.clicked() as u32;
            hover.push(ui.ctx().animate_bool_with_time(
                r.id.with("hover"),
                r.hovered(),
                HOVER_ANIM_S,
            ));
        });
        out.textures_delta.clear();
    }
    assert_eq!(clicks, 1);
    assert_eq!(hover[0], 0.0);
    assert!(
        hover.windows(2).all(|w| w[1] >= w[0]),
        "o fundo só cresce enquanto o mouse fica em cima: {hover:?}"
    );
    assert!(
        hover.iter().any(|h| *h > 0.0 && *h < 1.0),
        "passa por valores intermediários: {hover:?}"
    );
    assert_eq!(*hover.last().unwrap(), 1.0);
}

#[test]
fn every_screen_draws_headless_with_the_mouse_over_it() {
    let dir = std::env::temp_dir();
    let mut st = Store::default();
    let pid = st.add_project(
        "Projeto com um nome bem comprido para cortar",
        dir.clone(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let other = st.add_project("fechado", dir, AgentKind::Slim, Autonomy::Edit);
    st.add_session(other);
    st.project_mut(other).unwrap().collapsed = true;
    let sid = st.add_session(pid);
    let s = st.session_mut(sid).unwrap();
    s.title = "Uma sessão com título comprido o bastante para ganhar reticências".into();
    s.messages = vec![
        Msg::User { text: "oi".into(), at_ms: 1, model: "GPT-5.6 Sol".into() },
        Msg::Tool { id: "1".into(), name: "Bash".into(), input: "{\"command\":\"ls\"}".into(), output: Some("ok".into()), is_error: true, started_ms: 1, ended_ms: 2 },
        Msg::Tool { id: "2".into(), name: "Edit".into(), input: r#"{"file_path":"src/a.rs","old_string":"a","new_string":"b\nc"}"#.into(), output: Some("ok".into()), is_error: false, started_ms: 2, ended_ms: 3 },
        Msg::Assistant { text: "**Pronto** com `código`\n\n```bash\ncargo test --release -- --nocapture uma linha comprida o bastante para não caber na coluna do bloco de código\n```".into() },
        Msg::Status { text: "Concluído: 10 tokens de entrada, 2 de saída".into(), is_error: false, at_ms: 3 },
        // Pausa longa no mesmo dia: ganha a hora no meio da conversa.
        Msg::User { text: "e agora?".into(), at_ms: 1 + TURN_BREAK_MS, model: String::new() },
    ];
    st.selected_session = Some(sid);
    st.settings.two_line_rows = true;
    let ctx = headless();
    let mut app = App::new(st, None, None);
    let mut t = 0.0;
    // Em cada tela o mouse passa pela sidebar, pelo cabeçalho, pelo meio e pelo campo de mensagem.
    let mut sweep = |app: &mut App| {
        for pos in [
            (150.0, 70.0),
            (150.0, 215.0),
            (150.0, 250.0),
            (270.0, 250.0),
            (800.0, 24.0),
            (800.0, 400.0),
            (1100.0, 820.0),
        ] {
            t += 0.05;
            let mut out = ctx.run_ui(
                input(t, vec![egui::Event::PointerMoved(egui::pos2(pos.0, pos.1))]),
                |ui| app.frame(ui),
            );
            out.textures_delta.clear();
        }
    };
    sweep(&mut app);
    assert!(app.drawn.sidebar && app.drawn.header && app.drawn.composer);
    assert_eq!(
        (app.drawn.project_rows, app.drawn.session_rows),
        (2, 1),
        "o projeto recolhido esconde a sessão dele"
    );
    app.store.settings.show_workspace = true;
    for tab in [
        WsTab::Files,
        WsTab::Changes,
        WsTab::Terminal,
        WsTab::Context,
    ] {
        app.ws.tab = Some(tab);
        sweep(&mut app);
        assert!(app.drawn.workspace);
    }
    app.store.selected_session = None;
    sweep(&mut app);
    app.open_settings();
    for (tab, ..) in SETTINGS_TABS {
        app.dlg.settings_tab = tab;
        sweep(&mut app);
    }
    app.open_new_project();
    sweep(&mut app);
    assert!(
        app.dlg.dialog.is_some(),
        "passar o mouse não fecha o diálogo"
    );
}

#[test]
fn chat_column_keeps_the_open_width_while_side_columns_slide() {
    // Parado: a conta de sempre (margem de 48, teto de leitura).
    assert_eq!(chat_col(600.0, 0.0), 552.0);
    assert_eq!(chat_col(2000.0, 0.0), theme::TRANSCRIPT_MAX);
    // Deslizando: vale a largura de "tudo aberto", nunca mais larga que a de agora.
    assert_eq!(chat_col(1000.0, 400.0), 552.0);
    assert_eq!(
        chat_col(600.0, 400.0),
        theme::CHAT_MIN - 48.0,
        "não encolhe abaixo do mínimo da conversa"
    );
    assert_eq!(
        chat_col(300.0, 400.0),
        252.0,
        "nem passa da largura que existe"
    );
    // Com folga para o teto, o deslize não muda nada.
    assert_eq!(chat_col(2000.0, 500.0), theme::TRANSCRIPT_MAX);
    assert_eq!(chat_col(600.0, -50.0), 552.0, "valor negativo é ignorado");
}

#[test]
fn theme_enables_subpixel_binning_and_warms_core_glyphs_gradually() {
    let ctx = headless();
    assert!(
        ctx.global_style().visuals.text_options.subpixel_binning,
        "subpixel binning deve ficar ligado para kerning regular do Inter"
    );
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    let mut t = 0.0f64;
    for _ in 0..(theme::WARM_GLYPH_STEPS + 3) {
        t += 1.0 / 60.0;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    assert!(
        app.glyph_warm_step.is_none(),
        "aquecimento deve concluir nos primeiros quadros"
    );
    // Trocar o tamanho do texto reinicia o aquecimento assim que o egui aplica a nova escala no quadro seguinte.
    app.store.settings.text_scale = 1.25;
    for _ in 0..2 {
        t += 1.0 / 60.0;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    assert_eq!(
        app.glyph_warm_step,
        Some(0),
        "mudança de escala deve agendar novo aquecimento"
    );
    for _ in 0..(theme::WARM_GLYPH_STEPS + 2) {
        t += 1.0 / 60.0;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    assert!(
        app.glyph_warm_step.is_none(),
        "novo aquecimento deve concluir"
    );
}

#[test]
fn height_entry_keeps_two_widths_for_panel_toggles() {
    let mut map = HashMap::new();
    let flags = HeightEntry::flags(false, false, false);
    HeightEntry::record(&mut map, (1, 0), 120, 42, flags, 760.0, 84.0);
    HeightEntry::record(&mut map, (1, 0), 120, 42, flags, 496.0, 118.0);
    assert_eq!(
        map.get(&(1, 0)).and_then(|e| e.get(120, 42, flags, 760.3)),
        Some(84.0)
    );
    assert_eq!(
        map.get(&(1, 0)).and_then(|e| e.get(120, 42, flags, 495.8)),
        Some(118.0)
    );
    assert_eq!(
        map.get(&(1, 0)).and_then(|e| e.get(120, 42, flags, 600.0)),
        None
    );
    assert_eq!(
        map.get(&(1, 0)).and_then(|e| e.get(121, 42, flags, 760.0)),
        None
    );
    let other_flags = HeightEntry::flags(false, true, false);
    assert_eq!(
        map.get(&(1, 0))
            .and_then(|e| e.get(120, 42, other_flags, 760.0)),
        None
    );
}

#[test]
fn jobs_chip_says_what_runs_and_only_then_what_ended() {
    assert_eq!(
        jobs_summary(2, 3, 1),
        "2 comandos rodando",
        "rodando, os terminados ficam na lista"
    );
    assert_eq!(jobs_summary(1, 1, 0), "1 comando rodando");
    assert_eq!(jobs_summary(0, 1, 0), "1 comando terminado");
    assert_eq!(jobs_summary(0, 3, 2), "3 comandos terminados · 2 falharam");
}

#[test]
fn finished_jobs_pill_close_button_dismisses_all_done_jobs() {
    let cwd = std::env::temp_dir().join("slim-test-jobs-pill-close");
    let agent_sid = "sess-jobs-pill-close";
    crate::slim::demo_jobs(
        &cwd,
        agent_sid,
        &[
            ("echo 1", "completed", 1000, Some(0)),
            ("echo 2", "completed", 1000, Some(0)),
            ("echo 3", "completed", 1000, Some(0)),
            ("echo 4", "completed", 1000, Some(0)),
            ("echo 5", "completed", 1000, Some(0)),
            ("echo 6", "completed", 1000, Some(0)),
        ],
    );
    let mut st = Store::default();
    let pid = st.add_project("p", cwd, AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.session_mut(sid).unwrap().agent_session = Some(agent_sid.into());
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    let ctx = headless();
    let mut pill = egui::Rect::NOTHING;
    ctx.run_ui(input(0.0, Vec::new()), |ui| {
        let before = ui.cursor().top();
        app.work_strip(ui, sid);
        pill = egui::Rect::from_min_max(
            egui::pos2(0.0, before),
            egui::pos2(ui.min_rect().right(), before + 24.0),
        );
    })
    .textures_delta
    .clear();
    assert!(
        pill.width() > 60.0,
        "pílula de comandos terminados deve aparecer"
    );
    let close_pos = egui::pos2(pill.right() - 14.0, pill.center().y);
    let press = |pressed| egui::Event::PointerButton {
        pos: close_pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for (k, evs) in [
        vec![egui::Event::PointerMoved(close_pos)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ]
    .into_iter()
    .enumerate()
    {
        ctx.run_ui(input((k + 1) as f64 * 0.03, evs), |ui| {
            app.work_strip(ui, sid)
        })
        .textures_delta
        .clear();
    }
    assert_eq!(
        app.jobs_dismissed.get(&sid).map_or(0, |s| s.len()),
        6,
        "um clique no X deve dispensar todos os comandos terminados, não só os 3 visíveis"
    );
    let mut drawn_h = 0.0;
    ctx.run_ui(input(0.2, Vec::new()), |ui| {
        let before = ui.cursor().top();
        app.work_strip(ui, sid);
        drawn_h = ui.cursor().top() - before;
    })
    .textures_delta
    .clear();
    assert_eq!(
        drawn_h, 0.0,
        "pílula deve sumir completamente após clicar no X"
    );
}

/// Medição (não roda por padrão): tempo de CPU de cada quadro (layout + tesselação, sem GPU)
/// nas transições que animam (modais, abas de Configurações, paleta, troca de conversa,
/// sidebar e painel lateral), em duas passadas (1ª vez vs 2ª vez).
/// `cargo test --release --bin slim-desktop -- --ignored transition_frame_costs --nocapture`
#[test]
#[ignore]
fn transition_frame_costs() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut st = Store::default();
    let pid = st.add_project("p", root.clone(), AgentKind::Slim, Autonomy::Edit);
    let a = st.add_session(pid);
    let b = st.add_session(pid);
    st.selected_session = Some(a);
    let mut app = App::new(st, None, None);
    app.use_demo_accounts();
    for sid in [a, b] {
        if let Some(s) = app.store.session_mut(sid) {
            for k in 0..40 {
                s.messages.push(Msg::User { text: format!("Pergunta {k}: como o tema é aplicado em src/theme.rs e por que a sidebar engasga?"), at_ms: 0, model: String::new() });
                s.messages.push(Msg::Assistant { text: format!("Resposta {k}. Vou ler `src/theme.rs`.\n\n- primeiro ponto com **negrito** e `código`\n- segundo ponto bem mais longo para quebrar linha em larguras menores do que a coluna\n\n```rust\nfn main() {{\n    println!(\"{k}\");\n}}\n```\n\nPronto, mudou o que precisava e os testes passaram.") });
            }
        }
    }
    let ppp = std::env::var("PPP")
        .ok()
        .and_then(|v| v.parse::<f32>().ok());
    let ctx = headless();
    let mut t = 0.0f64;
    let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| -> f64 {
        let mut raw = input(t, events);
        if let Some(scale) = ppp {
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);
        }
        let t0 = std::time::Instant::now();
        let mut out = ctx.run_ui(raw, |ui| app.frame(ui));
        out.textures_delta.clear();
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        std::hint::black_box(prims);
        t0.elapsed().as_secs_f64() * 1000.0
    };
    fn key(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    fn esc() -> egui::Event {
        key(Key::Escape, egui::Modifiers::NONE)
    }
    let stats = |v: &mut Vec<f64>| {
        let first = v[0];
        v.sort_by(|a, b| a.total_cmp(b));
        let avg = v.iter().sum::<f64>() / v.len() as f64;
        format!(
            "1º {first:6.2} ms · médio {avg:6.2} · p90 {:6.2} · máx {:6.2}",
            v[v.len() * 9 / 10],
            v[v.len() - 1]
        )
    };
    let mut init = Vec::new();
    for _ in 0..30 {
        t += 1.0 / 60.0;
        init.push(frame(&mut app, t, Vec::new()));
    }
    let init_after_first = init[1..].iter().copied().fold(0.0f64, f64::max);
    let init_sum: f64 = init[1..10].iter().sum();
    eprintln!(
        "início (quadros 1..10)         soma {init_sum:6.2} ms · pico {init_after_first:6.2} ms"
    );
    type Step = Box<dyn Fn(&mut App) -> Vec<egui::Event>>;
    let steps: Vec<(&str, Step)> = vec![
        (
            "configurações abrir",
            Box::new(|app: &mut App| {
                app.open_settings();
                Vec::new()
            }),
        ),
        (
            "configurações aba provedores",
            Box::new(|app: &mut App| {
                app.dlg.settings_tab = SettingsTab::Providers;
                Vec::new()
            }),
        ),
        (
            "configurações aba MCP",
            Box::new(|app: &mut App| {
                app.dlg.settings_tab = SettingsTab::Mcp;
                Vec::new()
            }),
        ),
        (
            "configurações fechar",
            Box::new(move |_: &mut App| vec![esc()]),
        ),
        (
            "paleta abrir",
            Box::new(move |_: &mut App| vec![key(Key::P, egui::Modifiers::COMMAND)]),
        ),
        ("paleta fechar", Box::new(move |_: &mut App| vec![esc()])),
        (
            "novo projeto abrir",
            Box::new(|app: &mut App| {
                app.open_new_project();
                Vec::new()
            }),
        ),
        (
            "novo projeto fechar",
            Box::new(move |_: &mut App| vec![esc()]),
        ),
        (
            "busca abrir",
            Box::new(|app: &mut App| {
                app.sidebar.open = true;
                Vec::new()
            }),
        ),
        ("busca fechar", Box::new(move |_: &mut App| vec![esc()])),
        (
            "achar na conversa",
            Box::new(move |_: &mut App| vec![key(Key::F, egui::Modifiers::COMMAND)]),
        ),
        ("achar fechar", Box::new(move |_: &mut App| vec![esc()])),
        (
            "trocar de conversa",
            Box::new(move |app: &mut App| {
                app.store.selected_session = Some(b);
                Vec::new()
            }),
        ),
        (
            "voltar de conversa",
            Box::new(move |app: &mut App| {
                app.store.selected_session = Some(a);
                Vec::new()
            }),
        ),
        (
            "sidebar recolher",
            Box::new(|app: &mut App| {
                app.store.settings.sidebar_collapsed = true;
                Vec::new()
            }),
        ),
        (
            "sidebar expandir",
            Box::new(|app: &mut App| {
                app.store.settings.sidebar_collapsed = false;
                Vec::new()
            }),
        ),
        (
            "painel abrir",
            Box::new(|app: &mut App| {
                app.ws.tab = Some(WsTab::Files);
                app.store.settings.show_workspace = true;
                Vec::new()
            }),
        ),
        (
            "painel fechar",
            Box::new(|app: &mut App| {
                app.store.settings.show_workspace = false;
                Vec::new()
            }),
        ),
    ];
    // Duas passadas: a primeira paga o que é de uma vez só (glifos novos, caches); a segunda
    // mostra o que se repete a cada abertura.
    for (pass, (label, step)) in steps
        .iter()
        .map(|s| (1, s))
        .chain(steps.iter().map(|s| (2, s)))
    {
        let label = format!("{pass}ª {label}");
        let mut v = Vec::new();
        for k in 0..24 {
            t += 1.0 / 60.0;
            let events = if k == 0 { step(&mut app) } else { Vec::new() };
            v.push(frame(&mut app, t, events));
        }
        eprintln!("{label:<30} {}", stats(&mut v));
        for _ in 0..20 {
            t += 1.0 / 60.0;
            frame(&mut app, t, Vec::new());
        }
    }
}

/// Medição (não roda por padrão): tempo de CPU de cada quadro (layout + tesselação) enquanto o
/// painel direito abre e fecha em cada aba, com uma conversa longa ao lado e o projeto real.
/// `cargo test --release --bin slim-desktop -- --ignored panel_slide_frame_cost --nocapture`
#[test]
#[ignore]
fn panel_slide_frame_cost() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut st = Store::default();
    let pid = st.add_project("p", root.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.settings.show_workspace = false;
    let mut app = App::new(st, None, None);
    if let Some(s) = app.store.session_mut(sid) {
        for k in 0..40 {
            s.messages.push(Msg::User { text: format!("Pergunta {k}: como o tema é aplicado em src/theme.rs e por que a sidebar engasga?"), at_ms: 0, model: String::new() });
            s.messages.push(Msg::Assistant { text: format!("Resposta {k}. Vou ler `src/theme.rs`.\n\n- primeiro ponto com **negrito** e `código`\n- segundo ponto bem mais longo para quebrar linha em larguras menores do que a coluna\n\n```rust\nfn main() {{\n    println!(\"{k}\");\n}}\n```\n\nPronto, mudou o que precisava e os testes passaram.") });
        }
    }
    let ctx = headless();
    let mut t = 0.0f64;
    let frame = |app: &mut App, t: f64| -> f64 {
        app.drawn = Drawn::default();
        let t0 = std::time::Instant::now();
        let out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        std::hint::black_box(prims);
        t0.elapsed().as_secs_f64() * 1000.0
    };
    // Aquece (fontes, galleys da conversa).
    for _ in 0..30 {
        t += 1.0 / 60.0;
        frame(&mut app, t);
    }
    let stats = |v: &mut Vec<f64>| {
        let first = v[0];
        v.sort_by(|a, b| a.total_cmp(b));
        let avg = v.iter().sum::<f64>() / v.len() as f64;
        format!(
            "1º {first:6.2} ms · médio {avg:6.2} · p90 {:6.2} · máx {:6.2}",
            v[v.len() * 9 / 10],
            v[v.len() - 1]
        )
    };
    for tab in [
        WsTab::Files,
        WsTab::Changes,
        WsTab::Terminal,
        WsTab::Context,
        WsTab::Subagents,
    ] {
        for (label, open) in [("abrir ", true), ("fechar", false)] {
            app.ws.tab = Some(tab);
            app.store.settings.show_workspace = open;
            let mut v = Vec::new();
            for _ in 0..24 {
                t += 1.0 / 60.0;
                v.push(frame(&mut app, t));
            }
            eprintln!(
                "{:<10} {label}: {} · painel {} · msgs {}",
                format!("{tab:?}"),
                stats(&mut v),
                app.drawn.workspace,
                app.drawn.messages
            );
            // Assenta antes da próxima medição.
            for _ in 0..20 {
                t += 1.0 / 60.0;
                frame(&mut app, t);
            }
        }
    }
    // A sidebar esquerda também desliza.
    for (label, collapsed) in [("recolher", true), ("expandir", false)] {
        app.store.settings.sidebar_collapsed = collapsed;
        let mut v = Vec::new();
        for _ in 0..24 {
            t += 1.0 / 60.0;
            v.push(frame(&mut app, t));
        }
        eprintln!("sidebar    {label}: {}", stats(&mut v));
    }
}

#[test]
fn the_project_panel_slides_in_from_the_right_and_keeps_its_width() {
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.settings.show_workspace = true;
    let ctx = headless();
    let mut app = App::new(st, None, None);
    let mut panel = Id::NULL;
    let mut frame = |app: &mut App, t: f64| {
        app.drawn.workspace = false;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| {
            app.frame(ui);
            panel = ui.scope_id().with("painel");
        });
        out.textures_delta.clear();
        let st = egui::PanelState::load(&ctx, panel);
        (
            st.map_or(0.0, |s| s.size().x),
            app.drawn.workspace,
            st.map_or(0.0, |s| s.outer_rect.right()),
        )
    };
    let (w, shown, right) = frame(&mut app, 0.0);
    assert_eq!((w, shown), (theme::PANEL_WIDTH, true));
    assert_eq!(
        right, 1360.0,
        "o painel encosta na borda direita; a conversa fica no centro"
    );
    app.store.settings.show_workspace = false;
    frame(&mut app, 1.0);
    // No meio do deslize o painel ainda aparece, mais estreito.
    let (mid, shown, _) = frame(&mut app, 1.0 + theme::MOTION_PAGE as f64 / 2.0);
    assert!(
        shown && mid > 10.0 && mid < theme::PANEL_WIDTH - 100.0,
        "{mid}"
    );
    frame(&mut app, 2.0);
    assert!(!frame(&mut app, 2.1).1, "fechado, o painel some");
    app.store.settings.show_workspace = true;
    frame(&mut app, 3.0);
    assert!(frame(&mut app, 3.05).0 < theme::PANEL_WIDTH - 100.0);
    frame(&mut app, 4.0);
    let (w, shown, _) = frame(&mut app, 4.1);
    assert_eq!(
        (w, shown),
        (theme::PANEL_WIDTH, true),
        "a largura de antes volta"
    );
    // Trocar de aba não mexe na largura: o conteúdo mais largo (o terminal) não empurra o painel.
    for (n, tab) in WS_TABS.into_iter().enumerate() {
        app.ws.tab = Some(tab);
        frame(&mut app, 5.0 + n as f64);
        let (w, _, right) = frame(&mut app, 5.5 + n as f64);
        assert_eq!((w, right), (theme::PANEL_WIDTH, 1360.0), "aba {n}");
    }
}

#[test]
fn a_double_click_on_the_divider_slides_the_panel_back_to_its_width() {
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.settings.show_workspace = true;
    let ctx = headless();
    let mut app = App::new(st, None, None);
    let mut panel = Id::NULL;
    let mut frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(input(t, events), |ui| {
            app.frame(ui);
            panel = ui.scope_id().with("painel");
        });
        out.textures_delta.clear();
        egui::PanelState::load(&ctx, panel).map_or(0.0, |s| s.size().x)
    };
    let at = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 400.0));
    let button = |x: f32, pressed: bool| egui::Event::PointerButton {
        pos: egui::pos2(x, 400.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let edge = 1360.0 - theme::PANEL_WIDTH;
    assert_eq!(frame(&mut app, 0.0, vec![at(edge)]), theme::PANEL_WIDTH);
    frame(&mut app, 0.1, vec![button(edge, true)]);
    frame(&mut app, 0.2, vec![at(edge - 50.0)]);
    frame(&mut app, 0.3, vec![at(edge - 100.0)]);
    let wide = frame(&mut app, 0.4, vec![button(edge - 100.0, false)]);
    assert!((wide - (theme::PANEL_WIDTH + 100.0)).abs() < 2.0, "{wide}");
    // Dois cliques na divisória: ela desliza de volta, sem pular.
    let edge = 1360.0 - wide;
    frame(&mut app, 1.0, vec![button(edge, true), button(edge, false)]);
    frame(&mut app, 1.1, vec![button(edge, true), button(edge, false)]);
    let mid = frame(&mut app, 1.15, Vec::new());
    assert!(mid > theme::PANEL_WIDTH + 1.0 && mid < wide, "{mid}");
    frame(&mut app, 1.1 + theme::MOTION_MOVE as f64 + 0.05, Vec::new());
    assert_eq!(frame(&mut app, 1.5, Vec::new()), theme::PANEL_WIDTH);
    assert_eq!(
        frame(&mut app, 1.6, Vec::new()),
        theme::PANEL_WIDTH,
        "depois do deslize a largura fica"
    );
}

#[test]
fn a_provider_error_gets_a_title_and_keeps_the_raw_text_as_detail() {
    let raw = "provider error: tools.2.custom.input_schema: no anyOf at the top level\nTask remains pending verification.";
    assert_eq!(error_parts(raw), ("O provedor devolveu um erro".into(), "tools.2.custom.input_schema: no anyOf at the top level\nTask remains pending verification.".into()));
    assert_eq!(
        error_parts("Provider Error: 529 overloaded"),
        (
            "O provedor devolveu um erro".into(),
            "529 overloaded".into()
        )
    );
    assert_eq!(
        error_parts("provider error:"),
        ("O provedor devolveu um erro".into(), String::new())
    );
    assert_eq!(
        error_parts("  Não consegui criar o swarm: disco cheio  "),
        (
            "Não consegui criar o swarm: disco cheio".into(),
            String::new()
        )
    );
    assert_eq!(
        error_parts("Sem conexão\n\n detalhe "),
        ("Sem conexão".into(), "detalhe".into())
    );
    assert_eq!(
        error_parts("ok"),
        ("ok".into(), String::new()),
        "texto curto não quebra o corte do prefixo"
    );
}

#[test]
fn a_closed_dialog_fades_out_without_taking_keys_or_focus() {
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let ctx = headless();
    let mut app = App::new(st, None, None);
    let enter = || {
        vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(input(t, events), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    let title = |app: &App| app.store.session(sid).unwrap().title.clone();
    app.dlg.dialog = Some(Dialog::RenameSession {
        id: sid,
        title: "novo".into(),
        focus: true,
    });
    frame(&mut app, 0.0, Vec::new());
    frame(&mut app, 0.4, Vec::new());
    // Enter salva e fecha; o cartão continua na tela, saindo.
    frame(&mut app, 0.45, enter());
    assert_eq!(title(&app), "novo");
    assert!(app.dlg.dialog.is_none() && app.dlg.exit.is_some());
    // Saindo, ele não recebe teclas: outro Enter não salva de novo.
    app.store.session_mut(sid).unwrap().title = "outro".into();
    let focused = ctx.memory(|m| m.focused());
    frame(&mut app, 0.5, enter());
    assert_eq!(title(&app), "outro");
    let now = ctx.memory(|m| m.focused());
    assert!(
        now.is_none() || now == focused,
        "o campo dele não pega o foco: {now:?}"
    );
    frame(&mut app, 0.45 + MODAL_EXIT_S + 0.05, Vec::new());
    frame(&mut app, 0.45 + MODAL_EXIT_S + 0.1, Vec::new());
    assert!(app.dlg.exit.is_none());
}

#[test]
fn middle_elision_keeps_both_ends_and_the_length() {
    assert_eq!(elide_middle("~/curto", 20), "~/curto");
    let long = "~/Documents/Projetos/cliente-grande/servicos/api";
    let cut = elide_middle(long, 24);
    assert_eq!(cut.chars().count(), 24);
    assert_eq!(cut, "~/Docum…nde/servicos/api");
    assert!(cut.ends_with("servicos/api"), "{cut}");
    assert!(cut.contains('…'));
    // Larguras pequenas demais caem no corte do fim, sem entrar em pânico.
    assert_eq!(elide_middle("abcdefgh", 3), "abc…");
    assert_eq!(elide_middle("", 0), "");
    let ctx = headless();
    ctx.run_ui(input(0.0, vec![]), |ui| {
        let font = FontId::monospace(theme::MONO);
        let fit = fit_middle(ui.painter(), long, &font, 150.0);
        assert!(fit.contains('…') && fit.ends_with("api"), "{fit}");
        assert!(
            ui.painter()
                .layout_no_wrap(fit.clone(), font.clone(), Color32::WHITE)
                .size()
                .x
                <= 150.0
        );
        assert_eq!(fit_middle(ui.painter(), "~/a", &font, 150.0), "~/a");
    })
    .textures_delta
    .clear();
}

#[test]
fn a_copy_button_draws_a_check_for_a_moment_after_the_click() {
    let ctx = headless();
    let at = egui::pos2(14.0, 14.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let probe = |t: f64, events: Vec<egui::Event>| {
        let mut got = (false, None);
        ctx.run_ui(input(t, events), |ui| {
            let resp = icon_button(ui, "⧉", "Copiar", &theme::DARK);
            got = (
                resp.clicked(),
                ui.data(|d| d.get_temp::<f64>(resp.id.with("copiado"))),
            );
            // Outro ícone nunca vira ✓.
            assert_eq!(copy_check(ui, &resp, "↻"), None);
        })
        .textures_delta
        .clear();
        got
    };
    assert_eq!(
        probe(0.0, vec![egui::Event::PointerMoved(at)]),
        (false, None)
    );
    assert_eq!(
        probe(0.1, vec![click(true), click(false)]),
        (true, Some(0.1))
    );
    let check = |t: f64| {
        let mut got = None;
        ctx.run_ui(input(t, Vec::new()), |ui| {
            let resp = icon_button(ui, "⧉", "Copiar", &theme::DARK);
            got = copy_check(ui, &resp, "⧉");
        })
        .textures_delta
        .clear();
        got
    };
    let mid = check(0.2).unwrap();
    assert!(mid > 0.0 && mid < 1.0, "o ✓ ainda se desenha: {mid}");
    assert_eq!(check(0.1 + COPIED_S - 0.1), Some(1.0));
    assert_eq!(
        check(0.1 + COPIED_S + 0.1),
        None,
        "e some depois de `COPIED_S`"
    );
}

#[test]
fn a_new_tab_fades_in_from_the_side_of_the_old_one() {
    let ctx = headless();
    let probe = |t: f64, tab: usize| {
        let mut got = (0.0, 0.0);
        ctx.run_ui(input(t, Vec::new()), |ui| {
            let x0 = ui.available_rect_before_wrap().left();
            got = tab_enter(ui, Id::unique("abas"), tab, |ui| {
                (ui.opacity(), ui.max_rect().left() - x0)
            });
        })
        .textures_delta
        .clear();
        got
    };
    assert_eq!(probe(0.0, 0), (1.0, 0.0), "a primeira aba não anima");
    assert_eq!(
        probe(1.0, 2),
        (0.0, 4.0),
        "indo para a direita, chega da direita"
    );
    let (o, dx) = probe(1.0 + theme::MOTION_FAST as f64 / 2.0, 2);
    assert!(o > 0.3 && o < 1.0 && dx > 0.0 && dx < 4.0, "{o} {dx}");
    assert_eq!(probe(2.0, 2), (1.0, 0.0));
    assert_eq!(probe(3.0, 0), (0.0, -4.0));
}

#[test]
fn tabular_digits_take_the_same_cell_in_the_text_font() {
    let ctx = headless();
    ctx.run_ui(input(0.0, Vec::new()), |ui| {
        let font = FontId::proportional(theme::FS_SMALL);
        let w = |t: &str| tabular_width(ui.painter(), t, &font);
        // Iguais até o arredondamento do subpixel e o kerning entre a vírgula e o dígito.
        assert!((w("US$ 1,11") - w("US$ 8,88")).abs() < 0.5);
        assert!((w("1") - w("0")).abs() < 0.1 && (w("11") - w("88")).abs() < 0.1);
        assert!(w("10 s") > w("10"));
        let (job, _) = tabular_job(ui.painter(), "1.234 de 5", &font, Color32::WHITE);
        assert_eq!(job.text, "1.234 de 5");
        assert!(job.sections.iter().all(|x| x.format.font_id == font));
    })
    .textures_delta
    .clear();
}

#[test]
fn tabular_runs_split_digits_from_text() {
    let runs: Vec<(&str, bool)> = tabular_runs("Trabalhando há 2 min 15 s").collect();
    assert_eq!(
        runs,
        vec![
            ("Trabalhando há ", false),
            ("2", true),
            (" min ", false),
            ("15", true),
            (" s", false)
        ]
    );
    assert_eq!(tabular_runs("").count(), 0);
    assert_eq!(tabular_runs("42").collect::<Vec<_>>(), vec![("42", true)]);
}

#[test]
fn code_blocks_color_keywords_strings_numbers_and_comments() {
    let spans = |lang: &str, code: &str| -> Vec<(String, Tok)> {
        code_tokens(lang, code)
            .into_iter()
            .map(|(r, t)| (code[r].to_string(), t))
            .collect()
    };
    let own = |v: &[(&str, Tok)]| -> Vec<(String, Tok)> {
        v.iter().map(|(s, t)| (s.to_string(), *t)).collect()
    };
    use Tok::*;
    assert_eq!(
        spans(
            "Rust",
            "let x = \"a\\\"b\"; // fim\nfn f(n: u8) -> u8 { 1.5 + 0x1F + n.max(2) }"
        ),
        own(&[
            ("let", Keyword),
            ("\"a\\\"b\"", Str),
            ("// fim", Comment),
            ("fn", Keyword),
            ("f", Func),
            ("u8", Type),
            ("u8", Type),
            ("1.5", Number),
            ("0x1F", Number),
            ("max", Func),
            ("2", Number)
        ])
    );
    // Tipo pela inicial maiúscula, macro como função; no shell, o comando de cada trecho.
    assert_eq!(
        spans("ts", "const a: Foo = bar(1)"),
        own(&[
            ("const", Keyword),
            ("Foo", Type),
            ("bar", Func),
            ("1", Number)
        ])
    );
    assert_eq!(
        spans("rust", "println!(\"{}\", Vec::with_capacity(2))"),
        own(&[
            ("println", Func),
            ("\"{}\"", Str),
            ("Vec", Type),
            ("with_capacity", Func),
            ("2", Number)
        ])
    );
    assert_eq!(
        spans("bash", "$ cargo test | grep ok && ls -la"),
        own(&[("cargo", Func), ("grep", Func), ("ls", Func)])
    );
    assert_eq!(
        spans("yaml", "Name: Ana"),
        own(&[]),
        "no YAML, maiúscula não é tipo"
    );
    // `'` não abre texto em Rust (tempo de vida); comentário de bloco atravessa linhas.
    assert_eq!(
        spans("rs", "fn f<'a>() /* um\ndois */ x2"),
        own(&[("fn", Keyword), ("/* um\ndois */", Comment)])
    );
    // Aspas sem fechar param no fim da linha; `$#` no shell não é comentário.
    assert_eq!(
        spans("sh", "echo 'oi\nif [ $# -gt 0 ]; then # sim"),
        own(&[
            ("echo", Func),
            ("'oi", Str),
            ("if", Keyword),
            ("0", Number),
            ("then", Keyword),
            ("# sim", Comment)
        ])
    );
    assert_eq!(
        spans("SQL", "SELECT nome FROM t -- x"),
        own(&[("SELECT", Keyword), ("FROM", Keyword), ("-- x", Comment)])
    );
    // Escape no fim, texto não ASCII e linguagem desconhecida não quebram.
    assert_eq!(spans("py", "\"ç\\"), own(&[("\"ç\\", Str)]));
    assert!(spans("brainfuck", "let x = 1").is_empty());
    assert!(spans("", "let x = 1").is_empty());
    let job = code_job("let ç = 1;", "js", &theme::LIGHT);
    assert_eq!(job.text, "let ç = 1;");
    assert_eq!(
        job.sections
            .iter()
            .filter(|s| !s.byte_range.is_empty())
            .count(),
        4
    );
}

#[test]
fn toasts_pick_an_icon_and_undo_unarchives() {
    let mut app = App::new(Store::default(), None, None);
    app.toast("Mensagem na fila.");
    app.toast_with("Não consegui salvar: disco cheio", ToastIcon::Error, None);
    assert_eq!(
        (app.toasts[0].icon, app.toasts[1].icon),
        (ToastIcon::Info, ToastIcon::Error),
        "o ícone é o pedido, não adivinhado do texto"
    );
    assert!(
        app.toasts[1].life() > app.toasts[0].life(),
        "a falha fica mais na tela"
    );
    // O tempo com o mouse em cima não conta.
    app.toasts[0].paused = Duration::from_secs(3600);
    assert_eq!(app.toasts[0].age(), Duration::ZERO);
    app.toasts.clear();
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = app.store.add_session(pid);
    app.store.session_mut(sid).unwrap().archived = true;
    app.toast_with(
        "Sessão arquivada.",
        ToastIcon::Ok,
        Some(("Desfazer", ToastAction::Unarchive(sid))),
    );
    assert_eq!(
        app.toasts[0].action,
        Some(("Desfazer", ToastAction::Unarchive(sid)))
    );
}

#[test]
fn archiving_waits_for_the_row_and_undo_cancels_it() {
    let mut app = App::new(Store::default(), None, None);
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let (a, b) = (app.store.add_session(pid), app.store.add_session(pid));
    app.toggle_archive(a);
    app.toggle_archive(b);
    let at = app.archiving[&a];
    app.finish_archiving(at + ROW_ANIM_S / 2.0);
    assert!(
        !app.store.session(a).unwrap().archived,
        "a linha ainda está encolhendo"
    );
    app.undo_archive(b);
    app.finish_archiving(at + ROW_ANIM_S + 0.01);
    assert!(app.store.session(a).unwrap().archived);
    assert!(
        !app.store.session(b).unwrap().archived,
        "o Desfazer cancela a saída"
    );
    assert!(app.archiving.is_empty());
    // Desarquivar é na hora; com animações reduzidas, arquivar também.
    app.toggle_archive(a);
    assert!(!app.store.session(a).unwrap().archived);
    app.store.settings.reduce_motion = true;
    app.toggle_archive(a);
    assert!(app.store.session(a).unwrap().archived && app.archiving.is_empty());
}

#[test]
fn theme_mix_hits_both_ends() {
    assert_eq!(
        theme::mix(&theme::DARK, &theme::LIGHT, 0.0).page,
        theme::DARK.page
    );
    assert_eq!(theme::mix(&theme::DARK, &theme::LIGHT, 1.0), theme::LIGHT);
    let mid = theme::mix(&theme::DARK, &theme::LIGHT, 0.5);
    assert!(mid.page != theme::DARK.page && mid.page != theme::LIGHT.page && !mid.dark);
}

#[test]
fn keys_use_one_format() {
    assert_eq!(fmt_keys("⌘⇧P"), "⌘ ⇧ P");
    assert_eq!(fmt_keys("⇧Tab"), "⇧ Tab");
    assert_eq!(fmt_keys("⇧ Enter"), "⇧ Enter");
    assert_eq!(fmt_keys("↑↓"), "↑ ↓");
    assert_eq!(fmt_keys("⌘,"), "⌘ ,");
    assert_eq!(fmt_keys("Esc"), "Esc");
    assert_eq!(fmt_keys("›"), "›");
    assert_eq!(fmt_keys(""), "");
}

#[test]
fn inline_code_background_covers_only_the_code() {
    let ctx = headless();
    let mut found = Vec::new();
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        for text in ["leia `a.rs` e `b`", "sem código", "`só`"] {
            let g = ui
                .painter()
                .layout_job(inline_job(text, &theme::DARK, 14.5, theme::DARK.ink).0);
            let words: Vec<f32> = g.rows[0]
                .row
                .glyphs
                .iter()
                .filter(|c| c.chr == 'e')
                .map(|c| c.pos.x)
                .collect();
            found.push((inline_code_rects(&g), words));
        }
    });
    out.textures_delta.clear();
    let (rects, e_x) = &found[0];
    assert_eq!(rects.len(), 2, "um fundo por trecho");
    // O "e" do meio fica fora dos dois fundos.
    let mid_e = e_x[1];
    assert!(
        rects
            .iter()
            .all(|r| !(r.left()..=r.right()).contains(&mid_e))
    );
    assert!(rects[0].right() < rects[1].left());
    assert!(found[1].0.is_empty());
    assert_eq!(found[2].0.len(), 1);
}

#[test]
fn markdown_blocks_lists_quotes_and_code() {
    let text = "Oi\nlinha 2\n\n- um\n  continua\n  - dentro\n2. dois\n10) dez\n\n> citado\n> mais\n\n```rs\nlet x = 1;\n- não é lista\n```\n## Título";
    let b = md_blocks(text);
    assert_eq!(b[0], MdBlock::Para("Oi\nlinha 2".into()));
    assert_eq!(
        b[1],
        MdBlock::Item {
            level: 0,
            marker: "•".into(),
            text: "um continua".into()
        }
    );
    assert_eq!(
        b[2],
        MdBlock::Item {
            level: 1,
            marker: "•".into(),
            text: "dentro".into()
        }
    );
    assert_eq!(
        b[3],
        MdBlock::Item {
            level: 0,
            marker: "2.".into(),
            text: "dois".into()
        }
    );
    assert_eq!(
        b[4],
        MdBlock::Item {
            level: 0,
            marker: "10.".into(),
            text: "dez".into()
        }
    );
    assert_eq!(
        b[5],
        MdBlock::Quote {
            callout: None,
            text: "citado\nmais".into(),
        }
    );
    assert_eq!(
        b[6],
        MdBlock::Code {
            lang: "rs".into(),
            text: "let x = 1;\n- não é lista".into()
        }
    );
    assert_eq!(
        b[7],
        MdBlock::Heading {
            level: 2,
            text: "Título".into(),
        }
    );
    assert_eq!(b.len(), 8);
    // Código sem fechar ainda aparece; números grandes demais não viram lista.
    assert_eq!(
        md_blocks("```\nfn a()"),
        vec![MdBlock::Code {
            lang: String::new(),
            text: "fn a()".into()
        }]
    );
    assert_eq!(list_marker("2024. ano"), None);
    assert_eq!(list_marker("-sem espaço"), None);
}

#[test]
fn inline_spans_read_bold_italic_and_safe_links() {
    let s = inline_spans("**forte** e *leve* veja [docs](https://x.dev/a) ou https://y.com.");
    let texts: Vec<(&str, bool, bool, Option<&str>)> = s
        .iter()
        .map(|x| (x.text.as_str(), x.bold, x.italic, x.link.as_deref()))
        .collect();
    assert_eq!(
        texts,
        vec![
            ("forte", true, false, None),
            (" e ", false, false, None),
            ("leve", false, true, None),
            (" veja ", false, false, None),
            ("docs", false, false, Some("https://x.dev/a")),
            (" ou ", false, false, None),
            ("https://y.com", false, false, Some("https://y.com")),
            (".", false, false, None),
        ]
    );
    // Conta com asterisco e link perigoso ficam como texto.
    assert_eq!(inline_spans("2 * 3 = 6").len(), 1);
    let bad = inline_spans("[x](javascript:alert(1))");
    assert!(bad.iter().all(|x| x.link.is_none()));
    assert_eq!(safe_url("mailto:a@b.c"), Some("mailto:a@b.c".into()));
    assert_eq!(safe_url("file:///etc/passwd"), None);
}

#[test]
fn inline_job_reports_link_ranges_in_letters() {
    let (job, links) = inline_job(
        "ação `x` [aqui](https://a.b)",
        &theme::DARK,
        14.5,
        theme::DARK.ink,
    );
    assert_eq!(links.len(), 1);
    let chars: Vec<char> = job.text.chars().collect();
    let got: String = chars[links[0].0.clone()].iter().collect();
    assert_eq!(got, "aqui");
}

#[test]
fn git_marks_reach_files_and_parent_folders() {
    let root = Path::new("/p");
    let changes = vec![
        Change {
            code: "M".into(),
            path: "src/app/x.rs".into(),
            lines: None,
            staged: false,
            unstaged: true,
            untracked: false,
        },
        Change {
            code: "??".into(),
            path: "novo.txt".into(),
            lines: None,
            staged: false,
            unstaged: true,
            untracked: true,
        },
    ];
    let (files, dirs) = changed_paths(root, &changes);
    assert_eq!(
        files.get(Path::new("/p/src/app/x.rs")).map(String::as_str),
        Some("M")
    );
    assert!(dirs.contains(Path::new("/p/src")) && dirs.contains(Path::new("/p/src/app")));
    assert!(!dirs.contains(root), "a raiz não ganha ponto");
    let p = theme::DARK;
    assert_eq!(change_mark("??", &p).0, "A");
    assert_eq!(change_mark("D", &p).0, "D");
    assert_eq!(change_mark("R", &p).0, "R");
    assert_eq!(change_mark("UU", &p).0, "U");
    assert_eq!(change_mark("M", &p).0, "M");
    // Novo em verde, apagado e conflito em vermelho, modificado em âmbar (só ele).
    assert_eq!(change_mark("UU", &p).1, p.danger);
    assert_eq!(change_mark("M", &p).1, p.warning);
    assert_eq!(change_mark("??", &p).1, p.success);
    assert!(
        ["??", "D", "R", "UU", "AM"]
            .iter()
            .all(|c| change_mark(c, &p).1 != p.warning)
    );
}

#[test]
fn the_diffstat_bar_shows_both_sides_and_section_links_follow_the_scroll() {
    assert_eq!(
        diffstat_blocks(0, 0),
        (0, 0),
        "sem linha nenhuma, nada aceso"
    );
    assert_eq!(diffstat_blocks(15, 3), (4, 1));
    assert_eq!(diffstat_blocks(10, 0), (5, 0));
    assert_eq!(diffstat_blocks(0, 7), (0, 5));
    assert_eq!(
        diffstat_blocks(1, 99),
        (1, 4),
        "um lado pequeno ainda aparece"
    );
    assert_eq!(diffstat_blocks(99, 1), (4, 1));
    // Começo de cada seção e, por último, o fim da página (em pontos da tela).
    let tops = [100.0, 400.0, 700.0, 900.0, 1500.0];
    assert_eq!(
        section_in_view(&tops, 100.0, 600.0),
        0,
        "no alto, a primeira"
    );
    assert_eq!(
        section_in_view(&tops, 420.0, 920.0),
        1,
        "a que já passou do alto (com a barra presa)"
    );
    assert_eq!(
        section_in_view(&tops, 380.0, 880.0),
        1,
        "a que está logo abaixo da barra presa"
    );
    // No fim da página, a última que começa à vista (ela nunca chega ao alto).
    assert_eq!(
        section_in_view(&[-300.0, 0.0, 300.0, 500.0, 760.0], 0.0, 800.0),
        3
    );
    // Página que cabe inteira: sem rolar, fica a primeira.
    assert_eq!(
        section_in_view(&[0.0, 100.0, 200.0, 300.0, 400.0], 0.0, 800.0),
        0
    );
    assert_eq!(
        section_in_view(&[f32::MAX; 5], 0.0, 800.0),
        0,
        "antes do primeiro quadro"
    );
}

#[test]
fn names_get_a_steady_hue_and_files_a_tone_by_type() {
    assert_eq!(
        theme::tag_hue("slim-desktop"),
        theme::tag_hue(" Slim-Desktop "),
        "mesmo nome, mesmo tom"
    );
    assert!(
        ["a", "b", "site", "api-estoque", ""]
            .iter()
            .all(|n| theme::tag_hue(n) < 8)
    );
    let tones: HashSet<usize> = [
        "slim-desktop",
        "site-portfolio",
        "api-estoque",
        "outro",
        "mais um",
    ]
    .iter()
    .map(|n| theme::tag_hue(n))
    .collect();
    assert!(
        tones.len() >= 3,
        "nomes diferentes espalham pelos tons: {tones:?}"
    );
    let p = theme::DARK;
    assert_eq!(ws_file_tone("main.rs", &p), Some(theme::hue(1, &p)));
    assert_eq!(
        ws_file_tone("README.MD", &p),
        Some(theme::hue(5, &p)),
        "a extensão vale em maiúscula"
    );
    assert_eq!(ws_file_tone("Makefile", &p), None);
    assert!(
        matches!(ws_file_lead("Makefile", &p), Lead::Icon("📄")),
        "tipo sem tom fica neutro"
    );
    assert!(matches!(ws_file_lead("a.ts", &p), Lead::Tinted(_, _)));
    assert_eq!(line_numbers(3), "1\n2\n3");
    assert_eq!(
        line_numbers(10).lines().next(),
        Some(" 1"),
        "alinhados pela direita"
    );
    assert_eq!(line_numbers(10).lines().last(), Some("10"));
}

#[test]
fn sizes_initials_and_paths_read_well() {
    assert_eq!(fmt_size(820), "820 B");
    assert_eq!(fmt_size(4300), "4,2 KB");
    assert_eq!(fmt_size(1_363_149), "1,3 MB");
    assert_eq!(initials("slim-desktop"), "SD");
    assert_eq!(initials("Thiago Emanuel Veloso Santos"), "TS");
    assert_eq!(initials("app"), "A");
    assert_eq!(initials("  "), "");
    assert_eq!(initials("ação"), "A");
    // Medida falsa: cabe com até 20 letras.
    let fits = |t: &str| t.chars().count() <= 20;
    assert_eq!(elide_path("~/a/b", fits), "~/a/b");
    assert_eq!(
        elide_path("~/Documents/Craft/reason/app", fits),
        "~/…/Craft/reason/app"
    );
    assert_eq!(
        elide_path("~/Documents/Craft/reasonable/app", fits),
        "~/…/reasonable/app"
    );
    let settings: store::Settings = serde_json::from_str("{}").unwrap();
    assert!(
        settings.text_scale == 1.0 && settings.notify_done,
        "ajustes antigos ganham os padrões novos"
    );
    assert!(
        elide_path("~/x/um-nome-de-pasta-enorme", fits)
            .chars()
            .count()
            <= 24
    );
    assert_eq!(
        elide_path("/var/folders/ab/cdefghijklmnop/T/", fits),
        "/…/cdefghijklmnop/T"
    );
    assert_eq!(nearest_step(1.0), 1);
    assert_eq!(nearest_step(1.21), 3);
    assert_eq!(nearest_step(0.5), 0);
}

#[test]
fn dashed_outline_closes_on_itself() {
    let pts = rounded_rect_points(
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(100.0, 40.0)),
        10.0,
    );
    assert_eq!(pts.first(), pts.last());
    assert!(
        pts.iter()
            .all(|p| (-0.01..=100.01).contains(&p.x) && (-0.01..=40.01).contains(&p.y))
    );
}

#[test]
fn type_scale_and_control_heights_stay_in_order() {
    let fs = [
        theme::FS_CAPTION,
        theme::FS_SMALL,
        theme::FS_UI,
        theme::FS_READ,
        theme::FS_TITLE,
        theme::FS_PAGE,
    ];
    assert!(fs.windows(2).all(|w| w[0] < w[1]), "escala crescente");
    const {
        assert!(theme::MONO_SMALL < theme::MONO && theme::MONO < theme::FS_READ);
    }
    // Três alturas: ícone/pequeno, barra do campo, campo/botão; o campo é tão alto quanto o botão.
    assert_eq!((theme::ICON_BUTTON, theme::BUTTON_HEIGHT_SM), (28.0, 28.0));
    assert_eq!(theme::CONTROL_H, 32.0);
    assert_eq!(theme::BUTTON_HEIGHT, 36.0);
    // 9 + 18 (uma linha de texto) + 9 = 36.
    assert_eq!(FIELD_PAD.top + FIELD_PAD.bottom, 18);
}

#[test]
fn secondary_reads_as_enabled_and_disabled_primary_stays_legible() {
    let p = theme::LIGHT;
    let (_, _, text) = Btn::new("Cancelar", Kind::Secondary).colors(&p, 0.0, false);
    assert_eq!(text, p.ink, "secundário em repouso com o texto cheio");
    let (_, _, ghost) = Btn::new("Editar", Kind::Ghost).colors(&p, 0.0, false);
    assert_eq!(ghost, p.text2, "fantasma continua mais apagado");
    // O principal desligado não tem contorno (não vira um secundário) e o texto apagado ainda
    // se lê sobre o fundo dele, nos dois temas. O fundo é translúcido (pré-multiplicado): soma
    // com a página por baixo.
    let lum = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
    for p in [theme::LIGHT, theme::DARK] {
        let (fill, stroke, text) = disabled_solid(&p);
        assert_eq!(
            stroke,
            Color32::TRANSPARENT,
            "sem contorno no {}",
            if p.dark { "escuro" } else { "claro" }
        );
        let bg = lum(fill) + lum(p.page) * (1.0 - fill.a() as f32 / 255.0);
        assert!(
            (bg - lum(text)).abs() > 50.0,
            "contraste {bg} × {}",
            lum(text)
        );
        assert!(
            (bg - lum(p.page)).abs() > 8.0,
            "o fundo apagado ainda aparece na página"
        );
    }
}

#[test]
fn question_options_show_the_whole_description_and_answer_the_click() {
    let ctx = headless();
    let at = egui::pos2(30.0, 20.0);
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let long = "Uma descrição comprida que não cabe numa linha só e precisa quebrar, em vez de sumir numa dica";
    let (mut clicks, mut heights) = (0, (0.0, 0.0));
    let frames = [
        vec![],
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ];
    for (k, events) in frames.into_iter().enumerate() {
        let mut out = ctx.run_ui(input(k as f64 * 0.03, events), |ui| {
            ui.set_max_width(260.0);
            let a = option_row(ui, &theme::DARK, "Seguir o sistema", long);
            let b = option_row(ui, &theme::DARK, "Sempre escuro", "");
            clicks += a.clicked() as u32;
            heights = (a.rect.height(), b.rect.height());
        });
        out.textures_delta.clear();
    }
    assert_eq!(clicks, 1, "a opção responde ao clique");
    assert!(
        heights.0 > heights.1 + 30.0,
        "a descrição longa quebra e a linha cresce: {heights:?}"
    );
    assert!(
        heights.1 >= theme::ROW_H,
        "sem descrição, ao menos a altura de uma linha de menu"
    );
}

#[test]
fn tags_are_pills_at_least_as_wide_as_tall() {
    let ctx = headless();
    let mut widths = Vec::new();
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        for t in ["1", "Padrão", ""] {
            widths.push(tag_width(ui.painter(), t));
        }
    });
    out.textures_delta.clear();
    assert!(widths.iter().all(|w| *w >= TAG_H));
    assert!(widths[1] > widths[0]);
}

#[test]
fn disabled_button_ignores_clicks() {
    let ctx = headless();
    let at = egui::pos2(30.0, 20.0);
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut clicks = [0, 0];
    for (n, on) in [false, true].into_iter().enumerate() {
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
            vec![],
        ];
        for (k, events) in frames.into_iter().enumerate() {
            let mut out = ctx.run_ui(input((n * 10 + k) as f64 * 0.03, events), |ui| {
                clicks[n] += Btn::new("Criar projeto", Kind::Primary)
                    .enabled(on)
                    .show(ui, &theme::DARK)
                    .clicked() as u32;
            });
            out.textures_delta.clear();
        }
    }
    assert_eq!(
        clicks,
        [0, 1],
        "desligado não clica; o mesmo clique no ligado funciona"
    );
}

#[test]
fn short_name_keeps_first_and_last() {
    assert_eq!(short_name("Ana Maria Souza Lima"), "Ana Lima");
    assert_eq!(short_name("  Ana   Lima "), "Ana Lima");
    assert_eq!(short_name("Ana"), "Ana");
    assert_eq!(short_name(""), "");
}

#[test]
fn search_match_ignores_case_and_refuses_shifting_text() {
    assert_eq!(
        match_range("Corrigir testes do Parser", "parser"),
        Some(19..25)
    );
    assert_eq!(match_range("Configurações", "AÇÕ"), Some(8..13));
    assert_eq!(match_range("abc", "  "), None);
    assert_eq!(match_range("abc", "x"), None);
    // "İ" vira dois caracteres em minúsculas: as posições deixariam de bater, então não marca.
    assert_eq!(match_range("İstanbul", "stan"), None);
}

#[test]
fn a_painted_line_says_when_it_was_cut_and_the_sidebar_actions_share_columns() {
    headless()
        .run_ui(input(0.0, vec![]), |ui| {
            let paint = |text: &str, q: &str, max_w: f32| {
                paint_match(
                    ui.painter(),
                    egui::Pos2::ZERO,
                    text,
                    q,
                    FontId::proportional(theme::FS_UI),
                    Color32::WHITE,
                    Color32::GRAY,
                    max_w,
                )
            };
            assert!(!paint("Curto", "", 400.0));
            assert!(
                !paint("Curto", "cur", 400.0),
                "com o trecho marcado, cabe do mesmo jeito"
            );
            assert!(paint("Adicionar modo escuro nas configurações", "", 80.0));
            assert!(paint(
                "Adicionar modo escuro nas configurações",
                "modo",
                80.0
            ));
        })
        .textures_delta
        .clear();
    // A borda é do menu e as colunas ao lado, das ações diretas, em qualquer linha da sidebar.
    let [edge, beside] = edge_actions(egui::pos2(200.0, 50.0));
    assert_eq!(
        (edge.center(), beside.center()),
        (egui::pos2(186.0, 50.0), egui::pos2(162.0, 50.0))
    );
    let [e0, e1, e2] = edge_actions_n::<3>(egui::pos2(200.0, 50.0));
    assert_eq!((e0, e1), (edge, beside));
    assert_eq!(e2.center(), egui::pos2(138.0, 50.0));
    assert!(!e1.intersects(e2));
    for order in [
        SortOrder::Recent,
        SortOrder::Alphabetical,
        SortOrder::Manual,
    ] {
        assert!(
            SORT_CHOICES.iter().any(|c| c.0 == order),
            "{order:?} sem linha no menu de ordem"
        );
    }
}

#[test]
fn conversation_markdown_keeps_messages_and_skips_steps() {
    let mut s = session();
    s.title = "Tema escuro".into();
    s.messages = vec![
        Msg::User {
            text: "Faça o tema".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Thinking {
            text: "pensando".into(),
            at_ms: 1,
        },
        Msg::Tool {
            id: "1".into(),
            name: "Read".into(),
            input: String::new(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
        Msg::Assistant {
            text: "Pronto.".into(),
        },
        Msg::Status {
            text: "Concluído".into(),
            is_error: false,
            at_ms: 2,
        },
    ];
    let md = conversation_markdown(&s);
    assert_eq!(
        md,
        "# Tema escuro\n\n## Você\n\nFaça o tema\n\n## Agente\n\nPronto.\n\n_Concluído_\n"
    );
}

#[test]
fn radial_glow_fades_to_nothing_at_the_edge() {
    let m = crate::backdrop::radial_glow(
        egui::pos2(100.0, 100.0),
        Vec2::new(50.0, 30.0),
        (255, 255, 255),
        0.5,
    );
    assert_eq!(m.vertices[0].color.a(), 128, "centro com a força pedida");
    let edge = m.vertices.last().unwrap();
    assert_eq!(edge.color.a(), 0, "a borda some");
    assert!((edge.pos - egui::pos2(100.0, 100.0)).length() <= 50.01);
    assert!(m.indices.iter().all(|i| (*i as usize) < m.vertices.len()));
}

#[test]
fn status_from_old_saves_loads_without_time() {
    let m: Msg =
        serde_json::from_str(r#"{"Status":{"text":"Concluído","is_error":false}}"#).unwrap();
    assert!(matches!(m, Msg::Status { at_ms: 0, .. }));
}

#[test]
fn elide_keeps_short_text() {
    assert_eq!(elide_chars("abc", 5), "abc");
    assert_eq!(elide_chars("abcdef", 3), "abc…");
}

#[test]
fn done_frees_the_session_and_the_next_message_waits_for_the_exit() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-done-{}", store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.clone(),
        AgentKind::Mock,
        crate::agent::Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    let mut app = App::new(st, None, None);
    let until = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let t0 = Instant::now();
        while !done(app) && t0.elapsed() < Duration::from_secs(10) {
            app.pump();
            app.send_queued();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    app.send(sid, "um".into());
    assert!(app.runs.contains_key(&sid));
    // O "Concluído" libera a sessão mesmo que o processo ainda não tenha saído.
    until(&mut app, &|a| !a.runs.contains_key(&sid));
    assert!(!app.busy(sid));
    let msgs = &app.store.session(sid).unwrap().messages;
    assert!(
        matches!(msgs.last(), Some(Msg::Status { text, is_error: false, .. }) if text.starts_with("Concluído")),
        "{msgs:?}"
    );
    // Mensagem nova logo em seguida: entra na conversa já e começa quando o anterior sai.
    app.closing
        .entry(sid)
        .or_insert_with(|| (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())));
    app.send(sid, "dois".into());
    assert!(
        app.busy(sid) && !app.runs.contains_key(&sid),
        "espera o anterior sair"
    );
    assert!(
        matches!(app.store.session(sid).unwrap().messages.last(), Some(Msg::User { text, .. }) if text == "dois")
    );
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }
    until(&mut app, &|a| a.runs.contains_key(&sid));
    until(&mut app, &|a| {
        !a.busy(a.store.sessions[0].id) && a.closing.is_empty()
    });
    let msgs = &app.store.session(sid).unwrap().messages;
    let replies: Vec<&str> = msgs
        .iter()
        .filter_map(|m| {
            if let Msg::Assistant { text } = m {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(
        replies.contains(&"Recebi: um") && replies.contains(&"Recebi: dois"),
        "{replies:?}"
    );
    let done = msgs
        .iter()
        .filter(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")))
        .count();
    assert_eq!(
        done, 2,
        "a saída depois do Concluído não acrescenta nada: {msgs:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Uma volta do `background` sem tela, como o eframe faz com a janela coberta ou minimizada.
fn hidden_tick(ctx: &egui::Context, app: &mut App, focused: bool) -> egui::LogicOutput {
    ctx.run_logic(
        &egui::RawInput {
            focused,
            ..Default::default()
        },
        |ctx| app.background(ctx),
    )
}

/// As esperas pedidas ao egui (`request_repaint*`) enquanto `f` roda.
fn repaint_delays(ctx: &egui::Context, f: impl FnOnce()) -> Vec<Duration> {
    // Um pedido de repintura vale por duas voltas: as pendentes saem antes de medir.
    for _ in 0..3 {
        let _ = ctx.run_logic(&egui::RawInput::default(), |_| {});
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    ctx.set_request_repaint_callback(move |info| sink.lock().unwrap().push(info.delay));
    f();
    ctx.set_request_repaint_callback(|_| {});
    std::mem::take(&mut *seen.lock().unwrap())
}

fn asks_attention(out: &egui::LogicOutput) -> bool {
    out.viewport_commands.iter().any(|(_, cmds)| {
        cmds.iter()
            .any(|c| matches!(c, egui::ViewportCommand::RequestUserAttention(_)))
    })
}

#[test]
fn a_message_with_an_attachment_waits_for_the_agent_to_finish() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-steer-anexo-{}", store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tela.png"), b"png").unwrap();
    std::fs::write(dir.join("notas.txt"), b"notas").unwrap();
    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    let mut app = App::new(st, None, None);
    let (h, _tx, steers) = crate::slim::scripted_run_with_steers();
    app.runs.insert(sid, h);
    // Com imagem ou `@arquivo`: vai para a fila, com o aviso, e não entra na resposta em curso.
    assert!(app.steer(sid, "veja @tela.png".into()));
    assert!(app.steer(sid, "e leia @notas.txt".into()));
    assert_eq!(
        app.queued[&sid],
        ["veja @tela.png\n\ne leia @notas.txt"],
        "texto com texto junta, como na fila"
    );
    assert!(app.toasts.iter().any(|t| t.msg == ATTACHMENT_WAITS));
    assert!(steers().is_empty());
    // Texto puro (e um `@` que não é arquivo) vai para a resposta em curso.
    assert!(app.steer(sid, "mais curto, @todos".into()));
    assert_eq!(steers(), ["mais curto, @todos"]);
    assert_eq!(app.queued[&sid].len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_queue_is_saved_with_the_conversation_and_comes_back_paused() {
    let (mut app, sid, dir) = mock_app("fila-salva");
    let other = app.store.add_session(app.store.sessions[0].project_id);
    app.waiting.insert(sid, "esperando o anterior".into());
    app.queued.insert(sid, vec!["um".into(), "/revisar".into()]);
    app.save.dirty = false;
    app.sync_saved_queues();
    assert!(app.save.dirty);
    assert_eq!(
        app.store.session(sid).unwrap().queued,
        ["esperando o anterior", "um", "/revisar"]
    );
    assert!(app.store.session(other).unwrap().queued.is_empty());
    app.save.dirty = false;
    app.sync_saved_queues();
    assert!(!app.save.dirty, "sem mudança, nada a salvar");
    // Guardada no arquivo: volta igual; a conversa sem fila não grava o campo.
    let json = serde_json::to_string(&app.store).unwrap();
    assert_eq!(json.matches("\"queued\"").count(), 1, "{json}");
    let saved: Store = serde_json::from_str(&json).unwrap();
    // O app reabre: a fila volta pausada e a conversa diz por quê.
    let reopened = App::new(saved, None, None);
    assert_eq!(
        reopened.queued[&sid],
        ["esperando o anterior", "um", "/revisar"]
    );
    assert!(reopened.queue_held.contains(&sid) && !reopened.queued.contains_key(&other));
    assert!(reopened.store.session(sid).unwrap().messages.iter().any(|m| matches!(m, Msg::Status { text, is_error: false, .. } if text.starts_with("A fila desta conversa voltou pausada (3 mensagens)"))));
    assert!(reopened.store.session(other).unwrap().messages.is_empty());
    // A fila esvaziou: some do arquivo.
    app.waiting.clear();
    app.queued.clear();
    app.sync_saved_queues();
    assert!(app.save.dirty && app.store.session(sid).unwrap().queued.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_paused_connection_calls_the_person_and_is_not_a_stalled_agent() {
    let (mut app, sid, dir) = mock_app("pausa");
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    app.store.settings.notify_done = true;
    tx.send(AgentEvent::Paused(Some("HTTP 529 overloaded".into())))
        .unwrap();
    app.pump();
    assert!(app.attention);
    assert!(
        app.notices
            .iter()
            .any(|(_, text)| text == "A conexão com o provedor pausou: tente de novo ou pare"),
        "{:?}",
        app.notices
    );
    // Esperando a pessoa: o vigia não conta o tempo como agente parado.
    let long_ago = app.now_s() - crate::watchdog::PROMPT_S - 5.0;
    app.watch.insert(sid, crate::watchdog::Watch::new(long_ago));
    app.tick_watch(true);
    assert!(app.watch[&sid].stall(app.now_s()) < 1.0 && !app.watch[&sid].prompt_open());
    // A pessoa desligou o aviso: a pausa não chama.
    app.attention = false;
    app.notices.clear();
    app.store.settings.notify_done = false;
    tx.send(AgentEvent::Paused(None)).unwrap();
    tx.send(AgentEvent::Paused(Some("sem rede".into())))
        .unwrap();
    app.pump();
    assert!(!app.attention && app.notices.is_empty());
    assert_eq!(app.paused.get(&sid).map(String::as_str), Some("sem rede"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_jobs_command_lists_running_and_finished_commands() {
    let job = |id: &str, command: &str, elapsed_s, outcome: Option<&str>| crate::slim::JobView {
        id: id.into(),
        command: command.into(),
        state: String::new(),
        elapsed_s,
        user: true,
        outcome: outcome.map(str::to_string),
    };
    assert_eq!(
        jobs_list(&[], &[]),
        "Nenhum comando em segundo plano nesta conversa."
    );
    let running = [job("job_3", "npm test\n--watch", 75, None)];
    let done = [
        job("job_2", "cargo build", 4, Some("falhou · exit 2")),
        job("job_1", "ls", 0, Some("concluído")),
    ];
    assert_eq!(
        jobs_list(&running, &done),
        "• job_3 · npm test · 1 min 15 s\nTerminados:\n• job_2 · cargo build · 4 s · falhou · exit 2\n• job_1 · ls · 0 s · concluído\nVer a saída, interromper e parar ficam na linha dos comandos, acima do campo (com a saída dos últimos que terminaram)."
    );
    assert_eq!(
        jobs_list(&[], &done[1..]),
        "Nenhum comando em segundo plano rodando nesta conversa.\nTerminados:\n• job_1 · ls · 0 s · concluído\nA saída dos últimos que terminaram fica na linha dos comandos, acima do campo."
    );
}

#[test]
fn a_new_thinking_cycle_opens_a_new_block() {
    let mut s = session();
    let mut fin = false;
    for ev in [
        AgentEvent::ThinkingDelta("vou editar".into()),
        AgentEvent::ThinkingDelta(" o arquivo".into()),
        AgentEvent::Thinking("Preciso corrigir".into()),
        AgentEvent::ThinkingDelta(" o JSON".into()),
    ] {
        apply_event(&mut s, ev, Some(AgentKind::Slim), &mut fin);
    }
    let blocks: Vec<&str> = s
        .messages
        .iter()
        .filter_map(|m| {
            if let Msg::Thinking { text, .. } = m {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(blocks, ["vou editar o arquivo", "Preciso corrigir o JSON"]);
}

#[test]
fn doing_tells_waiting_from_working_and_names_who_is_silent() {
    use crate::slim::SubagentPulse;
    let tool = |name: &str, input: &str, output: Option<&str>| Msg::Tool {
        id: "t".into(),
        name: name.into(),
        input: input.into(),
        output: output.map(str::to_string),
        is_error: false,
        started_ms: 0,
        ended_ms: 0,
    };
    let subs = |live, paused| SubagentPulse {
        live,
        paused,
        mark: 0,
    };
    let cmd = tool("Bash", r#"{"command":"cargo test"}"#, None);

    // Preso na chamada: espera, mesmo com outra chamada do mesmo lote já respondida.
    let waiting = [
        tool("subagent", "{}", Some("ok")),
        tool("subagent", "{}", None),
        tool("subagent", "{}", Some("ok")),
    ];
    let d = Doing::of(&waiting, Some("Pensando"), subs(2, 1));
    assert_eq!(d, Doing::Delegating { live: 2, paused: 1 });
    assert_eq!(d.label().as_deref(), Some("Esperando 3 subagentes"));
    assert!(!d.waits_on_person());
    assert_eq!(
        d.stall_copy("42 s").0,
        "Os subagentes não dão sinal há 42 s"
    );
    let one = Doing::of(&[tool("subagent_control", "{}", None)], None, subs(1, 0));
    assert_eq!(one.label().as_deref(), Some("Esperando 1 subagente"));
    assert_eq!(one.stall_copy("30 s").0, "O subagente não dá sinal há 30 s");
    // Todos pausados: a vez é da pessoa.
    let held = Doing::of(&waiting, None, subs(0, 2));
    assert!(held.waits_on_person());
    assert_eq!(
        held.label().as_deref(),
        Some("Esperando você retomar 2 subagentes")
    );
    // Outro motor (o app não enxerga os subagentes): ainda assim é espera.
    assert_eq!(
        Doing::of(&[tool("Task", "{}", None)], None, subs(0, 0))
            .label()
            .as_deref(),
        Some("Esperando o subagente")
    );

    // Chamada de subagente já respondida (segundo plano): o agente segue por conta própria.
    let side = [tool("subagent", "{}", Some("id s1")), cmd.clone()];
    let d = Doing::of(&side, None, subs(2, 0));
    assert_eq!(
        d,
        Doing::Step {
            label: "Rodando cargo test".into(),
            parallel: 2
        }
    );
    assert_eq!(
        d.label().as_deref(),
        Some("Rodando cargo test · 2 subagentes em paralelo")
    );
    assert_eq!(
        d.stall_copy("31 s").0,
        "Rodando cargo test: sem saída há 31 s"
    );
    // Com os passos abertos, o cabeçalho só acrescenta o que a lista não mostra.
    assert_eq!(
        d.beyond_steps().as_deref(),
        Some("2 subagentes em paralelo")
    );
    assert_eq!(one.beyond_steps().as_deref(), Some("Esperando 1 subagente"));
    assert!(!d.waits_on_person());
    assert_eq!(
        Doing::of(&[cmd], None, subs(0, 0)).label().as_deref(),
        Some("Rodando cargo test")
    );
    // Passo antigo fechado antes do lote: não conta como espera.
    assert!(!awaits_subagents(&[
        tool("subagent", "{}", None),
        Msg::Assistant { text: "ok".into() },
        tool("Read", "{}", None)
    ]));

    // Entre passos: vale a fase do provedor; sem notícia, só os subagentes ao lado.
    let done = [tool("Read", "{}", Some("ok"))];
    assert_eq!(
        Doing::of(
            &done,
            Some("Preparando ferramenta · write · 4,2 KB"),
            subs(0, 0)
        )
        .stall_copy("35 s")
        .0,
        "Escrevendo arquivo · 4,2 KB há 35 s (sem novos bytes)"
    );
    assert_eq!(
        Doing::of(&done, Some("  "), subs(1, 0)).label().as_deref(),
        Some("1 subagente em paralelo")
    );
    let quiet = Doing::of(&done, None, subs(0, 0));
    assert_eq!(
        quiet,
        Doing::Model {
            label: None,
            parallel: 0
        }
    );
    assert_eq!(quiet.label(), None);
    assert_eq!(
        quiet.stall_copy("30 s").0,
        "O agente não manda nada há 30 s"
    );
    assert_eq!(
        Doing::of(
            &[Msg::Thinking {
                text: "hm".into(),
                at_ms: 0
            }],
            None,
            subs(1, 0)
        )
        .label()
        .as_deref(),
        Some("Pensando · 1 subagente em paralelo")
    );
}

fn mock_app(tag: &str) -> (App, u64, PathBuf) {
    let dir = std::env::temp_dir().join(format!("slim-desktop-{tag}-{}", store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.clone(),
        AgentKind::Mock,
        crate::agent::Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    (App::new(st, None, None), sid, dir)
}

#[test]
fn painting_alone_does_no_background_work_and_the_hidden_window_does_it_all() {
    let (mut app, sid, dir) = mock_app("hidden");
    let other = app.store.add_session(app.store.sessions[0].project_id);
    app.store.selected_session = Some(other);
    let ctx = headless();
    app.send(sid, "um".into());
    app.queued.insert(sid, vec!["dois".into()]);
    // Só a pintura: o agente de teste responde em milissegundos, mas ninguém lê.
    std::thread::sleep(Duration::from_millis(40));
    for k in 0..6 {
        let mut out = ctx.run_ui(input(k as f64 * 0.016, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    assert!(
        app.runs.contains_key(&sid),
        "`frame` não lê os eventos dos agentes"
    );
    // Fila de uma sessão livre e uma sessão acabando de ser arquivada: o desenho não mexe.
    app.queued.insert(other, vec!["para a outra".into()]);
    app.archiving.insert(other, app.now_s() - 10.0);
    let mut out = ctx.run_ui(input(1.0, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert!(
        app.queued.contains_key(&other) && app.archiving.contains_key(&other),
        "`frame` não manda a fila nem arquiva"
    );
    app.queued.remove(&other);
    assert!(
        !app.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .any(|m| matches!(m, Msg::Assistant { .. }))
    );
    // Janela escondida: só o `background`, sem passar pelo `ui`.
    app.drawn = Drawn::default();
    let replies = |a: &App| {
        a.store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .filter(|m| matches!(m, Msg::Assistant { text } if text.starts_with("Recebi")))
            .count()
    };
    let mut attention = 0;
    let t0 = Instant::now();
    while (replies(&app) < 2 || app.busy(sid)) && t0.elapsed() < Duration::from_secs(10) {
        attention += asks_attention(&hidden_tick(&ctx, &mut app, false)) as u32;
        std::thread::sleep(Duration::from_millis(2));
    }
    let msgs = &app.store.session(sid).unwrap().messages;
    let texts: Vec<&str> = msgs
        .iter()
        .filter_map(|m| {
            if let Msg::Assistant { text } = m {
                Some(text.as_str())
            } else {
                None
            }
        })
        .filter(|t| t.starts_with("Recebi"))
        .collect();
    assert_eq!(
        texts,
        ["Recebi: um", "Recebi: dois"],
        "o turno e a mensagem da fila rodaram sem tela"
    );
    assert!(app.queued.is_empty() && !app.busy(sid));
    assert_eq!(
        attention, 2,
        "um pedido de atenção por turno terminado, com a janela escondida"
    );
    assert!(
        app.notices.is_empty() && !app.attention,
        "os avisos saem na mesma volta"
    );
    assert!(
        app.store.session(sid).unwrap().unread,
        "a sessão que não está aberta fica como não lida"
    );
    assert!(
        app.archiving.is_empty() && app.store.session(other).unwrap().archived,
        "o arquivamento termina sem tela"
    );
    let statuses = msgs
        .iter()
        .filter(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")))
        .count();
    assert_eq!(statuses, 2, "cada evento é lido uma vez só: {msgs:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn attention_is_asked_only_when_the_person_is_not_looking() {
    let (mut app, _, dir) = mock_app("attention");
    let ctx = headless();
    let notice = |app: &mut App| {
        app.attention = true;
        app.notices
            .push(("Sessão".into(), "O agente terminou".into()));
    };
    notice(&mut app);
    assert!(
        !asks_attention(&hidden_tick(&ctx, &mut app, true)),
        "com a janela na frente não pede atenção"
    );
    assert!(
        app.notices.is_empty() && !app.attention,
        "e o aviso não fica guardado para depois"
    );
    notice(&mut app);
    assert!(asks_attention(&hidden_tick(&ctx, &mut app, false)));
    // Minimizada, mesmo que o sistema ainda a diga em foco.
    notice(&mut app);
    let mut raw = egui::RawInput {
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .minimized = Some(true);
    let out = ctx.run_logic(&raw, |ctx| app.background(ctx));
    assert!(asks_attention(&out), "minimizada conta como fora de vista");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_background_keeps_itself_called_while_there_is_work() {
    let (mut app, sid, dir) = mock_app("poll");
    let ctx = headless();
    assert_eq!(
        app.next_poll(),
        None,
        "parado, espera alguém acordar a tela"
    );
    assert!(
        repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false))).is_empty(),
        "e não pede volta nenhuma"
    );
    // Um agente saindo: uma volta por segundo, pedida de dentro do `background`.
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(5).unwrap(), Some(Instant::now())),
    );
    assert_eq!(app.next_poll(), Some(Duration::from_secs(1)));
    let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
    assert_eq!(asked, [Duration::from_secs(1)]);
    assert_eq!(app.poll, Some(Duration::from_secs(1)));
    // Um aviso do swarm na fila: o quadro é conferido várias vezes por segundo.
    app.swarm.rings.insert(sid, "ring".into());
    assert_eq!(app.next_poll(), Some(SWARM_POLL));
    app.swarm.rings.clear();
    // A tela mudou o que há para acompanhar (o agente saiu): pede outra volta já, e ela
    // acerta a espera.
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }
    // (Os primeiros quadros de um contexto pedem repintura de qualquer jeito: saem antes.)
    let paint = |app: &mut App, t: f64| {
        let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    let keep = app.poll;
    app.poll = app.next_poll();
    // (O aquecimento de glifos também pede um quadro por tamanho: sai antes de medir.)
    for k in 0..4 + theme::WARM_GLYPH_STEPS {
        paint(&mut app, k as f64 * 0.1);
    }
    assert!(
        repaint_delays(&ctx, || paint(&mut app, 5.0)).is_empty(),
        "nada mudou: o desenho não pede volta"
    );
    app.poll = keep;
    let asked = repaint_delays(&ctx, || paint(&mut app, 6.0));
    assert!(asked.contains(&Duration::ZERO), "{asked:?}");
    hidden_tick(&ctx, &mut app, false);
    assert_eq!(app.poll, None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_hidden_window_still_saves() {
    let (mut app, _, dir) = mock_app("save");
    let path = dir.join("state.json");
    app.save.state_path = Some(path.clone());
    let ctx = headless();
    app.mark_dirty();
    // Ainda não é hora: pede para voltar quando for, em vez de esperar a janela aparecer.
    let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
    assert!(app.save.dirty && !path.exists());
    assert!(
        asked
            .iter()
            .any(|d| *d > Duration::ZERO && *d <= SAVE_EVERY + Duration::from_millis(20)),
        "{asked:?}"
    );
    app.save.last_save = Instant::now() - SAVE_EVERY - Duration::from_millis(50);
    hidden_tick(&ctx, &mut app, false);
    assert!(!app.save.dirty);
    app.save_now();
    let (saved, _) = store::load(&path);
    assert_eq!(saved.sessions.len(), 1);
    // Depois de uma falha a nova tentativa espera bem mais (o aviso não se repete sem parar),
    // mas acontece sozinha.
    app.mark_dirty();
    app.save.failed = true;
    app.save.last_save = Instant::now();
    let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, false)));
    assert!(
        asked.len() == 1 && asked[0] > SAVE_RETRY - Duration::from_secs(1) && app.save.dirty,
        "{asked:?}"
    );
    app.save.last_save = Instant::now() - SAVE_RETRY - Duration::from_millis(50);
    hidden_tick(&ctx, &mut app, false);
    assert!(
        !app.save.dirty && !app.save.failed,
        "a nova tentativa deu certo"
    );
    // O que o desenho suja (um ajuste clicado) também é salvo sem esperar outro evento.
    // (O aquecimento de glifos pede um quadro por tamanho: sai antes de medir.)
    for k in 0..4 + theme::WARM_GLYPH_STEPS {
        let mut out = ctx.run_ui(input(k as f64 * 0.1, vec![]), |ui| {
            app.background(ui.ctx());
            app.frame(ui);
        });
        out.textures_delta.clear();
    }
    let asked = repaint_delays(&ctx, || {
        let mut out = ctx.run_ui(input(9.0, vec![]), |ui| {
            app.background(ui.ctx());
            app.frame(ui);
            app.mark_dirty();
        });
        out.textures_delta.clear();
    });
    assert!(
        asked.is_empty(),
        "sujo depois do desenho deste quadro: quem pede a volta é o quadro seguinte ({asked:?})"
    );
    let asked = repaint_delays(&ctx, || {
        let mut out = ctx.run_ui(input(9.1, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    });
    assert!(asked.contains(&SAVE_EVERY), "{asked:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_stalled_agent_prompt_needs_the_window_in_front() {
    let (mut app, sid, dir) = mock_app("watch");
    let ctx = headless();
    app.store.selected_session = Some(sid);
    app.runs.insert(sid, crate::agent::spawn_silent(5).unwrap());
    let long_ago = app.now_s() - crate::watchdog::PROMPT_S - 5.0;
    let stalled = |app: &mut App| {
        let mut w = crate::watchdog::Watch::new(long_ago);
        // Conferido a cada segundo até agora há pouco: sem salto de relógio (computador dormindo).
        let mut t = long_ago;
        while t < app.now_s() - 2.0 {
            w.tick(t, false);
            t += 1.0;
        }
        app.watch.insert(sid, w);
    };
    stalled(&mut app);
    hidden_tick(&ctx, &mut app, false);
    assert!(
        !app.watch[&sid].prompt_open(),
        "sem ninguém olhando, o aviso não abre"
    );
    // Em foco, mas coberta por outra janela: também não há ninguém olhando.
    stalled(&mut app);
    let mut raw = egui::RawInput {
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .occluded = Some(true);
    let _ = ctx.run_logic(&raw, |ctx| app.background(ctx));
    assert!(!app.watch[&sid].prompt_open());
    stalled(&mut app);
    let asked = repaint_delays(&ctx, || drop(hidden_tick(&ctx, &mut app, true)));
    assert!(
        app.watch[&sid].prompt_open(),
        "o foco vem da janela de agora, não do último quadro desenhado"
    );
    assert!(
        asked.contains(&Duration::ZERO),
        "o aviso que abriu pede o desenho: {asked:?}"
    );
    if let Some(h) = app.runs.remove(&sid) {
        h.stop();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn saver_writes_the_newest_state_and_reports_failures() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-saver-{}", store::now_ms()));
    let path = dir.join("state.json");
    let saver = Saver::start(path.clone(), HashMap::new());
    for k in 0..20 {
        saver.write(format!("{{\"v\":{k}}}").into_bytes()).unwrap();
    }
    assert_eq!(saver.finish(), Some(Ok(())));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"v\":19}",
        "o último sempre chega ao disco"
    );
    // Um arquivo no lugar da pasta: a gravação falha e o erro volta para a tela.
    let blocked = dir.join("arquivo");
    std::fs::write(&blocked, "x").unwrap();
    let saver = Saver::start(blocked.join("state.json"), HashMap::new());
    saver.write(b"{}".to_vec()).unwrap();
    assert!(matches!(saver.finish(), Some(Err(_))));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn app_saves_in_the_background_and_flushes_on_exit() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-app-save-{}", store::now_ms()));
    let path = dir.join("state.json");
    let mut st = Store::default();
    st.add_project(
        "p",
        dir.clone(),
        AgentKind::Slim,
        crate::agent::Autonomy::Edit,
    );
    let mut app = App::new(st, Some(path.clone()), None);
    app.mark_dirty();
    app.save_soon();
    assert!(!app.save.dirty);
    app.store.projects[0].name = "renomeado".into();
    app.save_now();
    let (loaded, _) = store::load(&path);
    assert_eq!(
        loaded.projects[0].name, "renomeado",
        "o salvamento ao sair vem depois do de fundo"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wrap_rows_md_cache_and_thinking_tail_work() {
    let mut rows = WrapRows::default();
    rows.prepare(4, 1, 80.0, 8.0, |_| 5);
    assert_eq!(rows.offsets, vec![0.0, 20.0, 40.0, 60.0, 80.0]);
    rows.apply_fixes(&[(0, 30.0), (1, 35.0)]);
    assert_eq!(rows.offsets, vec![0.0, 30.0, 65.0, 85.0, 105.0]);
    let r = rows.range(
        4,
        egui::Rect::from_min_max(egui::pos2(0.0, 31.0), egui::pos2(100.0, 66.0)),
    );
    assert_eq!(r, 1..3);

    let mut cache = HashMap::new();
    let a = md_blocks_cached(&mut cache, "hello **world**");
    let b = md_blocks_cached(&mut cache, "hello **world**");
    assert!(std::sync::Arc::ptr_eq(&a, &b));

    assert_eq!(thinking_tail("curto", 20), ("curto".into(), false));
    assert_eq!(thinking_tail("exato", 5), ("exato".into(), false));
    assert_eq!(thinking_tail("", 0), ("".into(), false));
    assert_eq!(thinking_tail("áéíóú", 5), ("áéíóú".into(), false));
    assert_eq!(thinking_tail("áéíóú!", 4), ("… íóú!".into(), true));
    let (tail, cut) = thinking_tail("primeira palavra segunda terceira quarta quinta", 18);
    assert!(cut && tail.starts_with("… ") && tail.contains("quinta") && !tail.contains("primeira"));
}

#[test]
fn find_in_conversation_matches_text_messages_only() {
    let msgs = vec![
        Msg::User {
            text: "Arrume o Parser".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Tool {
            id: "1".into(),
            name: "Read".into(),
            input: "parser.rs".into(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
        Msg::Assistant {
            text: "O parser está certo agora.".into(),
        },
        Msg::Status {
            text: "Concluído".into(),
            is_error: false,
            at_ms: 2,
        },
        Msg::Assistant {
            text: "Outra coisa".into(),
        },
    ];
    assert_eq!(
        find_hits(&msgs, "parser"),
        vec![0, 2],
        "sem diferenciar maiúsculas e sem passos"
    );
    assert_eq!(
        find_hits(&msgs, "  concluído "),
        vec![3],
        "linhas de status contam; espaços em volta não"
    );
    assert!(find_hits(&msgs, "").is_empty() && find_hits(&msgs, "   ").is_empty());
    assert!(find_hits(&msgs, "nada disso").is_empty());
}

#[test]
fn edit_steps_become_diffs() {
    use workspace::DiffKind::*;
    let kinds = |l: &[workspace::DiffLine]| {
        l.iter()
            .map(|d| (d.kind, d.text.clone()))
            .collect::<Vec<_>>()
    };
    // Edit: o começo e o fim iguais viram contexto (até 2 linhas), o meio sai e entra.
    let old = "a\nb\nc\nd\nvelho\ne\nf\ng";
    let new = "a\nb\nc\nd\nnovo\ne\nf\ng";
    assert_eq!(
        kinds(&pair_diff(old, new)),
        vec![
            (Same, "c".into()),
            (Same, "d".into()),
            (Del, "velho".into()),
            (Add, "novo".into()),
            (Same, "e".into()),
            (Same, "f".into())
        ]
    );
    assert!(
        pair_diff("igual", "igual").iter().all(|d| d.kind == Same),
        "sem mudança, só contexto"
    );
    assert_eq!(
        kinds(&pair_diff("", "x\ny")),
        vec![(Add, "x".into()), (Add, "y".into())]
    );
    let input =
        serde_json::json!({"file_path": "a.rs", "old_string": "x", "new_string": "y"}).to_string();
    assert_eq!(
        kinds(&edit_diff("Edit", &input).unwrap()),
        vec![(Del, "x".into()), (Add, "y".into())]
    );
    // MultiEdit: um separador entre as edições.
    let multi = serde_json::json!({"edits": [{"old_string": "a", "new_string": "b"}, {"old_string": "c", "new_string": "d"}]}).to_string();
    assert_eq!(
        kinds(&edit_diff("MultiEdit", &multi).unwrap()),
        vec![
            (Del, "a".into()),
            (Add, "b".into()),
            (Hunk, String::new()),
            (Del, "c".into()),
            (Add, "d".into())
        ]
    );
    // Write: o arquivo todo como acrescentado.
    let write = serde_json::json!({"file_path": "n.txt", "content": "um\ndois"}).to_string();
    assert_eq!(
        kinds(&edit_diff("Write", &write).unwrap()),
        vec![(Add, "um".into()), (Add, "dois".into())]
    );
    // Patch do Codex (texto puro ou dentro do JSON).
    let patch = "*** Begin Patch\n*** Update File: src/x.rs\n@@ fn main\n-antes\n+depois\n ctx\n*** End Patch";
    assert_eq!(
        kinds(&edit_diff("apply_patch", patch).unwrap()),
        vec![
            (Hunk, "src/x.rs".into()),
            (Hunk, "fn main".into()),
            (Del, "antes".into()),
            (Add, "depois".into()),
            (Same, "ctx".into())
        ]
    );
    let in_json = serde_json::json!({"patch": patch}).to_string();
    assert_eq!(edit_diff("apply_patch", &in_json).unwrap().len(), 5);
    assert_eq!(
        kinds(&patch_lines("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b")),
        vec![(Hunk, "-1 +1".into()), (Del, "a".into()), (Add, "b".into())]
    );
    // O diff que o Slim cortou termina com o aviso, e o aviso não conta como linha mudada.
    let cut = serde_json::json!({"path": "a.rs", "patch": "@@ -1,1 +1,1 @@\n-a\n+b\n@@ diff cortado: linhas omitidas @@\n"}).to_string();
    assert_eq!(
        kinds(&edit_diff("patch", &cut).unwrap()).last(),
        Some(&(Hunk, "diff cortado: linhas omitidas".into()))
    );
    assert!(edit_diff("Read", &input).is_none(), "só passos de edição");
    assert!(edit_diff("Edit", "{}").is_none(), "sem linhas, sem diff");
}

#[test]
fn header_shows_only_what_the_session_spent() {
    let status = |t: &str| Msg::Status {
        text: t.into(),
        is_error: false,
        at_ms: 0,
    };
    let msgs = vec![
        status("Concluído: 4 s, 2 passos, US$ 0,0615"),
        Msg::Assistant {
            text: "custa US$ 9".into(),
        },
        status("Concluído: US$ 1,50 (cache)"),
        status("Concluído: 3 s"),
    ];
    assert!(
        (session_cost(&msgs) - 1.5615).abs() < 1e-9,
        "{}",
        session_cost(&msgs)
    );
    assert_eq!(
        session_cost(&[status("US$ 2 no total")]),
        2.0,
        "o número sem a palavra depois"
    );
    assert_eq!(session_cost(&[status("US$ ,")]), 0.0, "lixo não conta");
    let codex = vec![
        status("Concluído: 1.234.567 tokens de entrada, 8.901 de saída"),
        status("Concluído: 10 tokens de entrada, 0 de saída"),
        Msg::Assistant {
            text: "Concluído: 5 tokens de entrada".into(),
        },
    ];
    assert_eq!(session_tokens(&codex), 1_243_478);
    assert_eq!(
        session_tokens(&[status("Concluído: x.1 tokens de entrada, .. de saída")]),
        0,
        "lixo não conta"
    );
    assert_eq!(
        session_tokens(&[status("Concluído: 4 s, 2 passos, US$ 0,06")]),
        0
    );
    assert_eq!(
        session_tokens(&[status("Erro: 5 tokens de entrada")]),
        0,
        "só as linhas de fim de turno"
    );
    assert_eq!(
        header_info(&msgs),
        "US$ 1,56",
        "o modelo fica no seletor do campo"
    );
    assert_eq!(header_info(&[]), "", "sem gasto, nada");
    assert_eq!(header_info(&codex), "1,2 mi tokens");
    assert_eq!(context_pct(86, 100), 86);
    assert_eq!(context_pct(1, 3), 33);
    // A cor muda nos mesmos números no anel e na barra: 80 avisa, 95 é perigo.
    let (p, calm) = (theme::DARK, Color32::WHITE);
    assert_eq!(
        [79, 80, 94, 95].map(|pct| context_color(pct, calm, &p)),
        [calm, p.warning, p.warning, p.danger]
    );
    let both: Vec<Msg> = codex.iter().cloned().chain(msgs.iter().cloned()).collect();
    assert_eq!(header_info(&both), "1,2 mi tokens  ·  US$ 1,56");
    assert_eq!(fmt_tokens(0), "0 tokens");
    assert_eq!(fmt_tokens(999), "999 tokens");
    assert_eq!(fmt_tokens(1_000), "1 mil tokens");
    assert_eq!(fmt_tokens(13_345), "13,3 mil tokens");
    assert_eq!(fmt_tokens(999_949), "999,9 mil tokens");
    assert_eq!(fmt_tokens(999_950), "1 mi tokens", "não vira 1000 mil");
    assert!(fmt_tokens(u64::MAX).ends_with(" mi tokens"));
}

#[test]
fn handoff_keeps_the_end_of_long_conversations() {
    let mut s = session();
    s.title = "Tema".into();
    s.messages = vec![
        Msg::User {
            text: "oi".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Assistant {
            text: "olá".into()
        },
    ];
    let t = handoff_text(&s);
    assert!(
        t.starts_with("Continuação da sessão \"Tema\"")
            && t.contains("olá")
            && t.ends_with("Siga de onde paramos."),
        "{t}"
    );
    assert!(!t.contains("começo cortado"));
    // Longa (com letras de 2 bytes para testar o corte): o começo sai, o fim fica.
    s.messages = vec![
        Msg::User {
            text: format!("INÍCIO {}", "ã".repeat(HANDOFF_MAX)),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Assistant { text: "FIM".into() },
    ];
    let t = handoff_text(&s);
    assert!(t.contains("(começo cortado)") && t.contains("FIM") && !t.contains("INÍCIO"));
    assert!(t.len() < HANDOFF_MAX + 200);
}

#[test]
fn pasted_images_round_trip_to_a_thumbnail() {
    let mut img = egui::ColorImage::filled([300, 150], Color32::from_rgb(200, 10, 10));
    img.pixels[0] = Color32::from_rgb(0, 0, 255);
    let path = save_pasted_image(&img).unwrap();
    assert!(path.starts_with(pasted_dir()) && path.extension().is_some_and(|e| e == "png"));
    let thumb = png_thumbnail(&path).unwrap();
    assert!(
        thumb.size[0] <= THUMB_PX && thumb.size[1] <= THUMB_PX,
        "{:?}",
        thumb.size
    );
    assert!(
        thumb.size[0].abs_diff(2 * thumb.size[1]) <= 2,
        "mantém a proporção: {:?}",
        thumb.size
    );
    assert_eq!(thumb.pixels[0], Color32::from_rgb(0, 0, 255));
    assert_eq!(
        thumb.pixels[thumb.pixels.len() - 1],
        Color32::from_rgb(200, 10, 10)
    );
    let _ = std::fs::remove_file(&path);
    assert!(save_pasted_image(&egui::ColorImage::filled([0, 0], Color32::WHITE)).is_err());
    assert!(png_thumbnail(Path::new("/não/existe.png")).is_none());
    // Arquivo que não é PNG.
    let junk = pasted_dir().join("nao-e-png.png");
    std::fs::write(&junk, b"texto").unwrap();
    assert!(png_thumbnail(&junk).is_none());
    let _ = std::fs::remove_file(&junk);
}

#[test]
fn drafts_stay_with_their_session() {
    let mut app = App::new(Store::default(), None, None);
    app.composer = "meio escrito".into();
    app.comp.attachments = vec!["a.png".into()];
    app.swap_draft(Some(Some(1)), Some(2));
    assert!(
        app.composer.is_empty() && app.comp.attachments.is_empty(),
        "a sessão 2 abre com o campo vazio"
    );
    app.composer = "outra".into();
    app.swap_draft(Some(Some(2)), Some(1));
    assert_eq!(
        (app.composer.as_str(), app.comp.attachments.len()),
        ("meio escrito", 1),
        "volta o rascunho da 1"
    );
    app.composer = "  ".into();
    app.comp.attachments.clear();
    app.swap_draft(Some(Some(1)), None);
    assert!(
        !app.drafts.contains_key(&Some(1)),
        "rascunho em branco não fica guardado"
    );
    assert_eq!(
        app.drafts.get(&Some(2)).map(|d| d.0.as_str()),
        Some("outra")
    );
    // Primeiro quadro (sem tela anterior): só traz o rascunho da que abriu.
    app.composer.clear();
    app.swap_draft(None, Some(2));
    assert_eq!(app.composer, "outra");
}

#[test]
fn notices_collapse_into_one_notification() {
    assert_eq!(notice_text(&[]), None);
    let one = [("Tema".to_string(), "O agente terminou".to_string())];
    assert_eq!(
        notice_text(&one),
        Some(("Tema".into(), "O agente terminou".into()))
    );
    let two = [
        one[0].clone(),
        ("Parser".to_string(), "Esperando sua resposta".to_string()),
    ];
    assert_eq!(
        notice_text(&two),
        Some(("2 sessões pedem atenção".into(), "Tema, Parser".into()))
    );
}

#[test]
fn a_long_pause_on_the_same_day_gets_the_time() {
    assert!(
        !turn_break(None, TURN_BREAK_MS * 3),
        "a primeira mensagem não"
    );
    assert!(
        !turn_break(Some(0), TURN_BREAK_MS * 3),
        "hora desconhecida não"
    );
    assert!(!turn_break(Some(10), 10 + TURN_BREAK_MS - 1));
    assert!(turn_break(Some(10), 10 + TURN_BREAK_MS));
    assert!(!turn_break(Some(500), 100), "relógio que volta não");
}

#[test]
fn a_folded_turn_counts_steps_and_distinct_edited_files() {
    let tool = |name: &str, input: &str, is_error: bool| Msg::Tool {
        id: "t".into(),
        name: name.into(),
        input: input.into(),
        output: Some(String::new()),
        is_error,
        started_ms: 1,
        ended_ms: 2,
    };
    let edit = |path: &str| serde_json::json!({ "file_path": path }).to_string();
    let msgs = vec![
        Msg::User {
            text: "ajuste".into(),
            at_ms: 1,
            model: String::new(),
        },
        tool("Bash", "{}", false),
        tool("Edit", &edit("a.rs"), false),
        tool("Edit", &edit("a.rs"), false),
        tool("Edit", &edit("b.rs"), true),
        Msg::Assistant {
            text: "pronto".into(),
        },
    ];
    assert_eq!(
        turn_fold_meta(&msgs),
        (4, 1),
        "quatro passos; a.rs conta uma vez e a edição que falhou não conta"
    );
    assert_eq!(
        turn_fold_meta(&msgs[..1]),
        (0, 0),
        "só o pedido: nenhum passo"
    );
}

#[test]
fn turn_files_sum_lines_per_file_and_main_file_wins_ties_by_order() {
    let mut files = Vec::new();
    add_turn_files(&mut files, &["a.rs".into()], Some((3, 1)));
    add_turn_files(&mut files, &["a.rs".into()], Some((2, 0)));
    add_turn_files(&mut files, &["b.rs".into(), "c.rs".into()], Some((9, 9)));
    add_turn_files(&mut files, &["d.rs".into()], None);
    assert_eq!(
        files[0],
        TurnFile {
            path: "a.rs".into(),
            added: 5,
            removed: 1,
            counted: true
        }
    );
    assert!(
        !files[1].counted && !files[2].counted,
        "um patch de vários arquivos não diz quanto foi de cada um"
    );
    assert_eq!((files[1].added, files[2].path.as_str()), (0, "c.rs"));
    assert!(!files[3].counted);
    assert_eq!(files.len(), 4);
    assert_eq!(main_file(&[]), None);
    assert_eq!(
        main_file(&["x".into(), "y".into(), "y".into()]),
        Some("y".into())
    );
    assert_eq!(
        main_file(&["x".into(), "y".into()]),
        Some("x".into()),
        "no empate, o primeiro"
    );
}

#[test]
fn shell_blocks_give_one_command_for_the_terminal() {
    assert_eq!(
        shell_command("bash", "cargo test\n"),
        Some("cargo test".into())
    );
    assert_eq!(
        shell_command(" Shell ", "# comentário\n\n  ls -la  \n"),
        Some("ls -la".into())
    );
    assert_eq!(
        shell_command("sh", "cargo build \\\n  --release"),
        Some("cargo build --release".into()),
        "continuações juntas"
    );
    assert_eq!(
        shell_command("console", "$ git status\nOn branch main\nnothing to commit"),
        Some("git status".into()),
        "a saída não é comando"
    );
    assert_eq!(
        shell_command("bash", "$ ls\nfoo bar\n$ pwd"),
        None,
        "dois comandos"
    );
    assert_eq!(shell_command("bash", "cd app\ncargo test"), None);
    assert_eq!(shell_command("rust", "fn main() {}"), None);
    assert_eq!(shell_command("bash", "\n# só comentário\n"), None);
    assert_eq!(shell_command("", "ls"), None, "sem linguagem não é shell");
}

#[test]
fn slash_and_mention_read_what_is_being_typed() {
    assert_eq!(slash_query("/sw"), Some("sw"));
    assert_eq!(slash_query("/"), Some(""));
    assert_eq!(
        slash_query("/swarm tarefa"),
        None,
        "depois do espaço já é a tarefa"
    );
    assert_eq!(slash_query("oi /swarm"), None);
    assert_eq!(mention_at("veja @src/a", 11), Some((5, "src/a")));
    assert_eq!(mention_at("@", 1), Some((0, "")));
    assert_eq!(
        mention_at("veja @src/a depois", 11),
        Some((5, "src/a")),
        "o cursor no fim da palavra"
    );
    assert_eq!(
        mention_at("veja @src/a", 8),
        None,
        "o cursor no meio da palavra"
    );
    assert_eq!(
        mention_at("mande para a@b.com", 18),
        None,
        "e-mail não é citação"
    );
    assert_eq!(
        mention_at("ação @ç", 7),
        Some((7, "ç")),
        "o cursor conta letras; o começo vem em bytes"
    );
    assert_eq!(mention_at("veja ", 5), None);
    assert_eq!(mention_at("x", 99), None, "cursor além do texto");
}

#[test]
fn picking_in_the_composer_menu_replaces_what_was_typed() {
    let ctx = headless();
    let mut app = App::new(Store::default(), None, None);
    app.composer = "mude @ap depois".into();
    let menu = ComposerMenu::Mention {
        range: 5..8,
        query: "ap".into(),
        hits: vec!["src/app.rs".into()],
        loading: false,
    };
    app.apply_menu_pick(&ctx, &menu, MenuPick::File("src/app.rs".into()));
    assert_eq!(app.composer, "mude @src/app.rs  depois");
    let caret = egui::text_edit::TextEditState::load(&ctx, composer_id())
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0);
    assert_eq!(
        caret,
        Some("mude @src/app.rs ".chars().count()),
        "o cursor vai para depois do arquivo"
    );
    app.apply_menu_pick(
        &ctx,
        &ComposerMenu::Slash(vec![]),
        MenuPick::Command(SWARM_COMMAND.into()),
    );
    assert_eq!(app.composer, "/swarm ");
    // Texto que mudou por baixo (a faixa não cabe mais): nada é cortado.
    app.composer = "@x".into();
    app.apply_menu_pick(&ctx, &menu, MenuPick::File("a".into()));
    assert_eq!(app.composer, "@x");
    let keys = (ComposerMenu::Slash(vec![]).key(), menu.key());
    assert_ne!(keys.0, keys.1);
    assert_eq!(menu.rows(), 1);
}

#[test]
fn the_composer_menu_offers_swarm_only_where_it_does_something() {
    let ctx = headless();
    let mut app = App::new(Store::default(), None, None);
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    // Sem skills neste projeto (a lista já lida, para nada ser lido do disco aqui).
    app.comp.skills_index = Some((
        std::env::temp_dir(),
        Instant::now(),
        std::sync::Arc::new(Vec::new()),
    ));
    app.composer = "/sw".into();
    assert!(
        matches!(app.composer_menu(&ctx, None, pid), Some(ComposerMenu::Slash(c)) if c.len() == 1)
    );
    app.composer = "/xyz".into();
    assert!(
        app.composer_menu(&ctx, None, pid).is_none(),
        "nenhum comando com esse começo"
    );
    let sid = app.store.add_session(pid);
    app.store.session_mut(sid).unwrap().swarm = Some(store::SwarmLink {
        role: Default::default(),
        id: "s1".into(),
        member: "coordenador".into(),
    });
    app.composer = "/".into();
    // Os outros comandos continuam todos lá, na ordem da lista.
    let rest = SLASH_COMMANDS
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| *n != SWARM_COMMAND);
    assert!(
        matches!(app.composer_menu(&ctx, Some(sid), pid), Some(ComposerMenu::Slash(c)) if c.iter().map(|(n, _)| n.as_str()).eq(rest)),
        "numa sessão de swarm o /swarm não faz nada"
    );
    // Esc fecha até o texto mudar.
    app.comp.cmd_hidden = Some("/".into());
    assert!(app.composer_menu(&ctx, None, pid).is_none());
    app.composer = "/s".into();
    assert!(app.composer_menu(&ctx, None, pid).is_some());
    assert!(app.comp.cmd_hidden.is_none());
}

#[test]
fn rows_scrolled_out_of_a_list_leave_the_accessibility_map() {
    let clip = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(200.0, 300.0));
    let row = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), Vec2::new(200.0, 32.0));
    assert_eq!(
        ax_visible(row(150.0), clip),
        Some(row(150.0)),
        "à vista, igual"
    );
    assert_eq!(
        ax_visible(row(80.0), clip),
        Some(egui::Rect::from_min_max(
            egui::pos2(0.0, 100.0),
            egui::pos2(200.0, 112.0)
        )),
        "metade: só a parte visível"
    );
    assert_eq!(ax_visible(row(20.0), clip), None, "acima da busca: some");
    assert_eq!(
        ax_visible(row(300.0), clip),
        None,
        "encostada na borda: some"
    );
}

#[test]
fn undoing_a_provider_switch_puts_the_project_model_back() {
    let mut app = App::new(Store::default(), None, None);
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    {
        let pr = app.store.project_mut(pid).unwrap();
        pr.model = "gpt-5.6-sol".into();
        pr.provider = "openai".into();
    }
    // O provedor de antes é o que já está em uso: só o projeto volta.
    let active = app.accounts.active;
    app.restore_model(
        pid,
        AgentKind::Slim,
        "claude-sonnet".into(),
        "anthropic".into(),
        "high".into(),
        active,
    );
    let pr = app.store.project(pid).unwrap();
    assert_eq!(
        (pr.model.as_str(), pr.provider.as_str(), pr.effort.as_str()),
        ("claude-sonnet", "anthropic", "high")
    );
    assert_eq!(app.accounts.active, active);
    let undo = ToastAction::RestoreModel {
        pid,
        agent: AgentKind::Slim,
        model: String::new(),
        provider: String::new(),
        effort: "high".into(),
        active: None,
    };
    app.toast_with(
        "O Slim passou a usar OpenAI, também no terminal.",
        ToastIcon::Info,
        Some(("Desfazer", undo.clone())),
    );
    assert_eq!(app.toasts[0].action, Some(("Desfazer", undo)));
}

#[test]
fn old_messages_load_without_a_model_and_empty_models_are_not_saved() {
    let old: Msg = serde_json::from_str(r#"{"User":{"text":"oi","at_ms":5}}"#).unwrap();
    assert_eq!(
        old,
        Msg::User {
            text: "oi".into(),
            at_ms: 5,
            model: String::new()
        }
    );
    assert!(!serde_json::to_string(&old).unwrap().contains("model"));
    let new = Msg::User {
        text: "oi".into(),
        at_ms: 5,
        model: "GPT-5.6 Sol".into(),
    };
    assert_eq!(
        serde_json::from_str::<Msg>(&serde_json::to_string(&new).unwrap()).unwrap(),
        new
    );
}

#[test]
fn effort_follows_what_each_model_accepts() {
    use slim_tui::api::LoginProvider as L;
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let mut app = App::new(st, None, None);
    app.accounts = crate::accounts::Accounts::demo("");
    let five = ["low", "medium", "high", "xhigh", "max"];
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-opus-5-5"),
        five,
        "a Anthropic não tem Ultra"
    );
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-sonnet-4-6"),
        ["low", "medium", "high", "max"]
    );
    assert!(
        app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), "claude-haiku-5-5")
            .is_empty(),
        "o Haiku não tem o ajuste"
    );
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, Some(L::OpenAiCodex), "gpt-5.6-sol"),
        five,
        "o que o catálogo diz"
    );
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, Some(L::OpenAiCodex), "nome-digitado")
            .len(),
        6,
        "fora do catálogo: a escolha é da pessoa"
    );
    app.accounts.catalogs[crate::accounts::index(L::Devin)] = Some(crate::accounts::Catalog {
        models: vec![crate::accounts::Model {
            id: "claude-opus-4-6".into(),
            name: "Claude Opus 4.6".into(),
            context_tokens: 200_000,
            efforts: vec!["off", "high"],
        }],
        source: crate::accounts::Source::Cache,
    });
    assert_eq!(
        app.effort_levels_for(AgentKind::Slim, Some(L::Devin), "claude-opus-4-6"),
        ["off", "high"],
        "a lane Off aparece quando o catálogo Devin a declara"
    );
    assert_eq!(
        app.default_effort_for(Some(L::Anthropic), "claude-opus-5-5"),
        Some("medium"),
        "o padrão do Opus 5.5"
    );
    assert_eq!(
        app.default_effort_for(Some(L::Anthropic), "claude-sonnet-4-6"),
        Some("high")
    );
    assert_eq!(
        app.default_effort_for(Some(L::Anthropic), "claude-haiku-5-5"),
        None,
        "o Haiku não tem o ajuste"
    );
    assert_eq!(
        app.default_effort_for(Some(L::OpenAiCodex), "gpt-5.6-sol"),
        None,
        "sem padrão documentado"
    );
    let mut proj = app.store.project(pid).unwrap().clone();
    proj.provider = crate::accounts::meta(L::Anthropic).store_key.to_string();
    proj.effort = "ultra".into();
    assert_eq!(
        app.run_effort(&proj, "claude-opus-5-5"),
        "",
        "o Ultra do GPT não quebra o Claude"
    );
    proj.effort = "xhigh".into();
    assert_eq!(app.run_effort(&proj, "claude-opus-5-5"), "xhigh");
    assert_eq!(app.run_effort(&proj, "claude-haiku-5-5"), "");
    // Sem modelo escolhido no provedor em uso: vale o padrão dele (gpt-5.6-sol na demonstração).
    proj.provider = crate::accounts::meta(L::OpenAiCodex).store_key.to_string();
    proj.effort = " max ".into();
    assert_eq!(app.run_effort(&proj, ""), "max");
    proj.effort = "ultra".into();
    assert_eq!(app.run_effort(&proj, ""), "");
    proj.effort = String::new();
    assert_eq!(
        app.run_effort(&proj, "gpt-5.6-sol"),
        "",
        "padrão continua padrão"
    );
    proj.provider = crate::accounts::meta(L::Devin).store_key.to_string();
    proj.effort = "off".into();
    assert_eq!(app.run_effort(&proj, "claude-opus-4-6"), "off");
    proj.provider = crate::accounts::meta(L::Anthropic).store_key.to_string();
    assert_eq!(
        app.run_effort(&proj, "claude-opus-4-6"),
        "",
        "off não vaza para a Anthropic"
    );
}

#[test]
fn effort_above_the_new_models_default_falls_back_to_it() {
    let five = ["low", "medium", "high", "xhigh", "max"];
    assert_eq!(
        effort_for_new_model("high", &five, Some("medium")),
        "",
        "Alto num Opus 5.5 volta ao Médio"
    );
    assert_eq!(
        effort_for_new_model("medium", &five, Some("medium")),
        "medium"
    );
    assert_eq!(effort_for_new_model("low", &five, Some("medium")), "low");
    assert_eq!(
        effort_for_new_model("ultra", &five, Some("medium")),
        "",
        "nível que o modelo não aceita some"
    );
    assert_eq!(effort_for_new_model("", &five, Some("medium")), "");
    assert_eq!(
        effort_for_new_model("high", &five, None),
        "high",
        "sem padrão documentado, a escolha fica"
    );
    assert_eq!(
        effort_reset_note(Some("medium")),
        "Esforço voltou ao padrão do modelo (Médio)."
    );
    assert_eq!(
        effort_reset_note(None),
        "Esforço voltou ao padrão do modelo."
    );
}

#[test]
fn markdown_blocks_cover_rules_checklists_and_tables() {
    let src = "---\n- [ ] pendente\n- [x] feito\n\n| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n";
    let blocks = md_blocks(src);
    assert!(matches!(blocks.first(), Some(MdBlock::Rule)), "{blocks:?}");
    assert!(
        blocks
            .iter()
            .any(|b| matches!(b, MdBlock::Check { done: false, text, .. } if text == "pendente"))
    );
    assert!(
        blocks
            .iter()
            .any(|b| matches!(b, MdBlock::Check { done: true, text, .. } if text == "feito"))
    );
    assert!(blocks.iter().any(|b| matches!(b, MdBlock::Table { header: true, rows, .. } if rows == &[vec!["Col A", "Col B"], vec!["1", "2"]])));
}

#[test]
fn path_lang_and_composer_tokens_are_recognized() {
    assert_eq!(path_lang(Path::new("src/main.rs")), "rs");
    assert_eq!(path_lang(Path::new("Cargo.toml")), "toml");
    assert_eq!(path_lang(Path::new("README")), "");
    let job = composer_layout_job(
        "/compact leia @src/main.rs",
        400.0,
        &FontId::proportional(theme::FS_UI),
        &theme::DARK,
    );
    assert!(
        job.sections
            .iter()
            .any(
                |s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "/compact"
                    && s.format.underline != Stroke::NONE
            )
    );
    assert!(
        job.sections
            .iter()
            .any(
                |s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "@src/main.rs"
                    && s.format.background != Color32::TRANSPARENT
            )
    );
}

#[test]
fn command_palette_opens_with_cmd_p_and_draws_headless() {
    let mut st = Store::default();
    let pid = st.add_project(
        "Projeto",
        std::env::temp_dir(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    let ctx = headless();
    let cmd_p = egui::Event::Key {
        key: Key::P,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    let mut out = ctx.run_ui(input(0.0, vec![cmd_p]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert!(matches!(
        app.dlg.dialog,
        Some(Dialog::CommandPalette { .. })
    ));
    let mut out = ctx.run_ui(
        input(0.05, vec![egui::Event::Text("config".into())]),
        |ui| app.frame(ui),
    );
    out.textures_delta.clear();
    let esc = egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut out = ctx.run_ui(input(0.10, vec![esc]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert!(app.dlg.dialog.is_none());
}

#[test]
fn workspace_helpers_handle_icons_and_inline_find() {
    assert_eq!(ws_file_icon("Cargo.toml"), "⚙");
    assert_eq!(ws_file_icon("run.sh"), ">_");
    assert_eq!(ws_file_icon("index.html"), "🌐");
    assert_eq!(ws_file_icon("main.rs"), "📄");

    let ctx = headless();
    let mut hits = 0usize;
    ctx.run_ui(input(0.0, vec![]), |ui| {
        let job = egui::text::LayoutJob::simple(
            "Tema claro e tema escuro".into(),
            FontId::proportional(14.0),
            Color32::WHITE,
            400.0,
        );
        let galley = ui.painter().layout_job(job);
        hits = find_match_rects(&galley, "tema").len();
    })
    .textures_delta
    .clear();
    assert_eq!(hits, 2);
}

#[test]
fn cooperative_chat_pin_disengages_on_upward_scroll_and_reengages_at_bottom() {
    // Roda para cima solta imediatamente, mesmo com pouco conteúdo oculto (< 40 px).
    assert!(!update_chat_pin(
        true,
        Some((200.0, 400.0)),
        195.0,
        400.0,
        18.0,
        10.0,
        false
    ));
    // Arrastar a barra de rolagem ou PageUp (offset diminui sem o conteúdo encolher) também solta.
    assert!(!update_chat_pin(
        true,
        Some((250.0, 500.0)),
        200.0,
        500.0,
        50.0,
        0.0,
        false
    ));
    // Crescimento de conteúdo mantendo offset fixo sem rolar para cima mantém fixado.
    assert!(update_chat_pin(
        true,
        Some((200.0, 500.0)),
        200.0,
        530.0,
        30.0,
        0.0,
        false
    ));
    // Solto, rolar de volta até o fim (hidden <= 8) reengata.
    assert!(update_chat_pin(
        false,
        Some((180.0, 500.0)),
        200.0,
        500.0,
        4.0,
        -20.0,
        false
    ));
    // Botão "ir para o fim" (jump) sempre reengata.
    assert!(update_chat_pin(
        false,
        Some((100.0, 800.0)),
        100.0,
        800.0,
        300.0,
        0.0,
        true
    ));
}

#[test]
fn codemode_and_smart_step_grouping_preserve_hierarchy_and_recovery() {
    let tool =
        |id: &str, name: &str, input: &str, output: Option<&str>, is_error: bool| Msg::Tool {
            id: id.into(),
            name: name.into(),
            input: input.into(),
            output: output.map(str::to_string),
            is_error,
            started_ms: 1000,
            ended_ms: 2000,
        };
    let steps = vec![
        tool("c1", "codemode", "const a = 1;", Some("{}"), false),
        tool(
            "c1:1",
            "read",
            r#"{"path":"src/theme.rs"}"#,
            Some("fn apply()"),
            false,
        ),
        tool(
            "c1:2",
            "search",
            r#"{"query":"set_visuals"}"#,
            Some("1: set_visuals"),
            false,
        ),
        tool("c1:3", "mcp", "github.issues", Some("[]"), false),
        tool(
            "c2",
            "codemode",
            "await slim.patch({ path: \"src/app.rs\" })",
            Some("codemode failed after 1 tool call(s); ...\nError: boom\n    at eval:1:1"),
            true,
        ),
        tool(
            "r1",
            "Read",
            r#"{"file_path":"src/a.rs"}"#,
            Some("a"),
            false,
        ),
        tool("g1", "Grep", r#"{"pattern":"foo"}"#, Some("1: foo"), false),
        tool(
            "e1",
            "Edit",
            r#"{"file_path":"src/app.rs"}"#,
            Some("ok"),
            false,
        ),
        tool(
            "e2",
            "Edit",
            r#"{"file_path":"src/app.rs"}"#,
            Some("patched src/app.rs"),
            false,
        ),
    ];
    assert_eq!(codemode_children(&steps, 0), 3);
    assert_eq!(codemode_children(&steps, 4), 0);
    assert_eq!(
        codemode_summary(&steps[1..4], |_, _, _| String::new()),
        "3 chamadas (leu, buscou, MCP)"
    );
    assert_eq!(
        codemode_script_label("await slim.patch({ path: \"src/app.rs\", edits: [] })").as_deref(),
        Some("patch em app.rs")
    );
    assert_eq!(
        codemode_clean_failure(
            "codemode failed after 1 tool call(s); ...\nError: boom\n    at eval:1:1"
        ),
        "Error: boom\n    at eval:1:1"
    );
    assert!(is_trivial_edit_output("ok"));
    assert!(is_trivial_edit_output(
        "patched src/app.rs; 2 edits applied"
    ));
    assert!(!is_trivial_edit_output(
        "warning: line offset changed\nfoo\nbar"
    ));

    // c2 falhou, mas há passos posteriores bem-sucedidos -> erro recuperado.
    assert!(step_is_recovered(&steps, 4, false));
    // Sem passos posteriores e turno não recuperado -> erro não recuperado.
    assert!(!step_is_recovered(&steps[..5], 4, false));
    assert!(step_is_recovered(&steps[..5], 4, true));

    let mask = vec![false; steps.len()];
    let groups = smart_step_groups(&steps, &mask, |k, _, _| match k {
        7 | 8 => Some("src/app.rs".to_string()),
        _ => None,
    });
    assert_eq!(
        groups,
        vec![
            (0, SmartGroup::CodeMode { children: 3 }),
            (
                5,
                SmartGroup::Explore {
                    len: 2,
                    reads: 1,
                    searches: 1,
                    analyses: 0
                }
            ),
            (
                7,
                SmartGroup::SameFileEdit {
                    len: 2,
                    file: "src/app.rs".to_string()
                }
            ),
        ]
    );
}

#[test]
fn reduce_motion_syncs_egui_animation_time_and_quiets_spinner() {
    let ctx = headless();
    // Aquece os primeiros passes internos do egui (fontes/layout) antes de medir repaint_delay.
    for step in 0..3 {
        let mut out = ctx.run_ui(input(step as f64 * 0.05, vec![]), |_ui| {});
        out.textures_delta.clear();
    }
    theme::sync_animation_time(&ctx, true);
    assert_eq!(ctx.global_style().animation_time, 0.0);
    ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
    let mut out = ctx.run_ui(input(0.20, vec![]), |ui| {
        spinner(ui, egui::pos2(20.0, 20.0), 5.0, theme::DARK.text2);
    });
    out.textures_delta.clear();
    let delay = out.viewport_output.values().next().map(|v| v.repaint_delay);
    assert_eq!(
        delay,
        Some(Duration::MAX),
        "com reduce_motion o spinner não pede repaint contínuo"
    );

    theme::sync_animation_time(&ctx, false);
    assert_eq!(ctx.global_style().animation_time, theme::MOTION_MOVE);
    ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
    let mut out = ctx.run_ui(input(0.25, vec![]), |ui| {
        spinner(ui, egui::pos2(20.0, 20.0), 5.0, theme::DARK.text2);
    });
    out.textures_delta.clear();
    let delay = out
        .viewport_output
        .values()
        .next()
        .map(|v| v.repaint_delay)
        .unwrap_or(Duration::MAX);
    assert!(
        delay <= Duration::from_millis(40),
        "sem reduce_motion o spinner anima a ~30 Hz (delay={delay:?})"
    );
}

#[test]
fn mode_per_session_transition_hint_and_handoff_bundle() {
    let mut st = Store::default();
    let pid = st.add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Full);
    let s1 = st.add_session(pid);
    let s2 = st.add_session(pid);
    let mut app = App::new(st, None, None);

    // Conversa sem passos de ferramenta alterna silenciosamente (sem faixa de sugestão).
    app.set_autonomy(Some(s1), pid, Autonomy::Code);
    assert_eq!(app.effective_autonomy(Some(s1), pid), Autonomy::Code);
    assert_eq!(app.effective_autonomy(Some(s2), pid), Autonomy::Full);
    assert!(!app.mode_hints.contains_key(&s1));

    // Conversa com histórico de ferramentas aciona a faixa ao cruzar Code ↔ Full e dispensa se voltar.
    {
        let s = app.store.session_mut(s1).unwrap();
        s.title = "Refatorar tema".into();
        s.messages.push(Msg::User {
            text: "Ajuste o tema".into(),
            at_ms: 1,
            model: "Sol".into(),
        });
        s.messages.push(Msg::Tool {
            id: "1".into(),
            name: "Read".into(),
            input: r#"{"file_path":"src/theme.rs"}"#.into(),
            output: Some("fn apply()".into()),
            is_error: false,
            started_ms: 1,
            ended_ms: 2,
        });
        s.messages.push(Msg::Tool {
            id: "2".into(),
            name: "Edit".into(),
            input: r#"{"file_path":"src/app.rs","old_string":"a","new_string":"b"}"#.into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 2,
            ended_ms: 3,
        });
        s.messages.push(Msg::Assistant {
            text: "Ajustei o tema em src/app.rs.".into(),
        });
    }
    app.set_autonomy(Some(s1), pid, Autonomy::Full);
    assert_eq!(
        app.mode_hints.get(&s1),
        Some(&ModeTransitionHint {
            from: Autonomy::Code,
            to: Autonomy::Full
        })
    );
    app.set_autonomy(Some(s1), pid, Autonomy::Code);
    assert!(
        !app.mode_hints.contains_key(&s1),
        "voltar ao modo de origem dispensa a sugestão"
    );

    // Handoff coleta arquivos editados antes dos lidos e omite os passos de ferramenta do texto.
    let b = handoff_bundle(app.store.session(s1).unwrap());
    assert_eq!(
        b.files,
        vec![
            ("src/app.rs".to_string(), true),
            ("src/theme.rs".to_string(), false)
        ]
    );
    let prompt = compose_handoff_prompt(&b, "Agora rode os testes.");
    assert!(prompt.contains("src/app.rs (editado)"));
    assert!(prompt.contains("src/theme.rs"));
    assert!(prompt.contains("Agora rode os testes."));
    assert!(
        !prompt.contains("fn apply()"),
        "saídas de ferramentas antigas ficam de fora do handoff"
    );

    // Abrir nova conversa em Code Mode via handoff cria sessão limpa no modo alvo com chip e origem.
    app.continue_in_new_session_in_mode(s1, Some(Autonomy::Code));
    let new_sid = app.store.selected_session.unwrap();
    assert_ne!(new_sid, s1);
    assert_eq!(app.effective_autonomy(Some(new_sid), pid), Autonomy::Code);
    assert!(app.handoffs.contains_key(&new_sid));
    assert_eq!(
        app.store
            .session(new_sid)
            .unwrap()
            .continued_from
            .as_ref()
            .map(|c| c.session_id),
        Some(s1)
    );
}

#[test]
fn friendly_live_activity_and_post_assistant_phase_handle_file_writing() {
    assert_eq!(
        friendly_live_activity("Preparando ferramenta · write · 0 B"),
        "Escrevendo arquivo"
    );
    assert_eq!(
        friendly_live_activity("Preparando ferramenta · write · 14,2 KB"),
        "Escrevendo arquivo · 14,2 KB"
    );
    assert_eq!(
        friendly_live_activity("Preparando ferramenta · patch · 3,1 KB"),
        "Editando arquivo · 3,1 KB"
    );
    assert_eq!(
        friendly_live_activity("Preparando ferramenta · shell · 0 B"),
        "Preparando comando"
    );
    assert_eq!(
        friendly_live_activity("Preparando programa · 0 B"),
        "Preparando programa"
    );
    assert_eq!(
        friendly_live_activity("Preparando programa · 2,4 KB"),
        "Preparando programa · 2,4 KB"
    );

    assert_eq!(
        live_post_assistant_phase(Some(&"Preparando ferramenta · write · 4,2 KB".into()))
            .as_deref(),
        Some("Escrevendo arquivo · 4,2 KB")
    );
    assert_eq!(
        live_post_assistant_phase(Some(&"Pensando".into())).as_deref(),
        Some("Pensando")
    );
    assert_eq!(
        live_post_assistant_phase(Some(&"O provedor está respondendo".into())),
        None
    );
    assert_eq!(live_post_assistant_phase(None), None);
}

#[test]
fn shift_enter_inserts_newline_instead_of_sending() {
    let ctx = headless();
    let mut app = App::new(Store::default(), None, None);
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = app.store.add_session(pid);
    app.store.selected_session = Some(sid);
    app.comp.skills_index = Some((
        std::env::temp_dir(),
        Instant::now(),
        std::sync::Arc::new(Vec::new()),
    ));
    app.composer = "linha 1".into();

    // Primeiro quadro foca o campo; o segundo envia Shift+Enter.
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        ui.memory_mut(|m| m.request_focus(composer_id()));
        app.composer_box(ui, Some(sid));
    });
    out.textures_delta.clear();

    let shift_enter = egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    };
    let mut out = ctx.run_ui(input(0.05, vec![shift_enter]), |ui| {
        app.composer_box(ui, Some(sid));
    });
    out.textures_delta.clear();

    assert!(
        app.composer.contains('\n'),
        "Shift+Enter deve inserir quebra de linha, não enviar (composer={:?})",
        app.composer
    );
    assert!(
        app.store.session(sid).unwrap().messages.is_empty(),
        "Shift+Enter não pode enviar a mensagem"
    );
}

#[test]
fn tool_may_mutate_workspace_skips_readonly_tools() {
    let msgs = vec![
        Msg::Tool {
            id: "c1".into(),
            name: "read".into(),
            input: "{}".into(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
        Msg::Tool {
            id: "c2".into(),
            name: "search".into(),
            input: "{}".into(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
        Msg::Tool {
            id: "c3".into(),
            name: "patch".into(),
            input: "{}".into(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
        Msg::Tool {
            id: "c4".into(),
            name: "shell".into(),
            input: "{}".into(),
            output: None,
            is_error: false,
            started_ms: 0,
            ended_ms: 0,
        },
    ];
    assert!(!tool_may_mutate_workspace(&msgs, "c1"));
    assert!(!tool_may_mutate_workspace(&msgs, "c2"));
    assert!(tool_may_mutate_workspace(&msgs, "c3"));
    assert!(tool_may_mutate_workspace(&msgs, "c4"));
    assert!(tool_may_mutate_workspace(&msgs, "desconhecido"));
}

#[test]
fn session_row_hover_pin_archive_and_menu_actions() {
    let mut app = App::new(Store::default(), None, None);
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let other = app.store.add_session(pid);
    let sid = app.store.add_session(pid);
    // Marca a sessão como criada antes da janela para entrar com scale = 1.0 sem animação.
    app.store.session_mut(sid).unwrap().created_ms = 0;
    app.store.session_mut(sid).unwrap().title =
        "Sessão com título longo o suficiente para testar as ações de hover".into();
    app.store.selected_session = Some(other);
    let now = store::now_ms();

    let ctx = headless();
    let draw = |ui: &mut egui::Ui, app: &mut App| -> egui::Rect {
        ui.allocate_ui(Vec2::new(260.0, 80.0), |ui| {
            app.session_row(ui, sid, now);
        })
        .response
        .rect
    };

    // Frame inicial mede a geometria da linha.
    let mut row_rect = egui::Rect::NOTHING;
    ctx.run_ui(input(0.0, vec![]), |ui| {
        row_rect = draw(ui, &mut app);
    })
    .textures_delta
    .clear();
    let [dots, arch, pin] = edge_actions_n::<3>(egui::pos2(row_rect.right(), row_rect.center().y));

    // 1) Hover + clique no pin fixa a sessão sem trocar a sessão selecionada.
    ctx.run_ui(input(0.05, vec![egui::Event::PointerMoved(pin.center())]), |ui| {
        draw(ui, &mut app);
    })
    .textures_delta
    .clear();
    click_at(&ctx, pin.center(), 0.10, |ui| {
        draw(ui, &mut app);
    });
    assert!(app.store.session(sid).unwrap().pinned, "clique no pin fixa");
    assert_eq!(
        app.store.selected_session,
        Some(other),
        "clicar no pin não pode selecionar a sessão"
    );

    // 2) Segundo clique no pin desafixa a sessão sem trocar a seleção.
    click_at(&ctx, pin.center(), 0.25, |ui| {
        draw(ui, &mut app);
    });
    assert!(!app.store.session(sid).unwrap().pinned, "segundo clique desafixa");
    assert_eq!(app.store.selected_session, Some(other));

    // 3) Hover + clique no arquivar inicia o arquivamento e não troca a seleção.
    ctx.run_ui(
        input(0.35, vec![egui::Event::PointerMoved(arch.center())]),
        |ui| {
            draw(ui, &mut app);
        },
    )
    .textures_delta
    .clear();
    click_at(&ctx, arch.center(), 0.40, |ui| {
        draw(ui, &mut app);
    });
    assert!(
        app.archiving.contains_key(&sid),
        "clique em arquivar inicia animação de arquivamento"
    );
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.store.selected_session, Some(other));
    // Disparo duplicado enquanto ainda encolhe é ignorado e não duplica toast.
    app.toggle_archive(sid);
    assert_eq!(app.toasts.len(), 1);

    // 4) Quando já arquivada: pin não atua no hover; botão de arquivo desarquiva sem selecionar.
    app.archiving.remove(&sid);
    app.store.session_mut(sid).unwrap().archived = true;
    ctx.run_ui(
        input(0.55, vec![egui::Event::PointerMoved(pin.center())]),
        |ui| {
            draw(ui, &mut app);
        },
    )
    .textures_delta
    .clear();
    click_at(&ctx, pin.center(), 0.60, |ui| {
        draw(ui, &mut app);
    });
    assert!(
        !app.store.session(sid).unwrap().pinned,
        "sessão arquivada não expõe pin no hover"
    );
    app.store.selected_session = Some(other);
    ctx.run_ui(
        input(0.75, vec![egui::Event::PointerMoved(arch.center())]),
        |ui| {
            draw(ui, &mut app);
        },
    )
    .textures_delta
    .clear();
    click_at(&ctx, arch.center(), 0.80, |ui| {
        draw(ui, &mut app);
    });
    assert!(
        !app.store.session(sid).unwrap().archived,
        "clique no ícone de arquivo desarquiva sessão arquivada"
    );
    assert_eq!(app.store.selected_session, Some(other));

    // 5) Clique nos três pontinhos abre o menu sem selecionar a sessão.
    ctx.run_ui(
        input(0.95, vec![egui::Event::PointerMoved(dots.center())]),
        |ui| {
            draw(ui, &mut app);
        },
    )
    .textures_delta
    .clear();
    click_at(&ctx, dots.center(), 1.00, |ui| {
        draw(ui, &mut app);
    });
    let menu_id = Id::unique(("sess-menu", sid));
    assert!(
        egui::Popup::is_id_open(&ctx, menu_id),
        "botão de três pontinhos continua abrindo o menu da sessão"
    );
    assert_eq!(app.store.selected_session, Some(other));
    // Fecha o popup antes de testar o clique no corpo da linha.
    egui::Popup::close_id(&ctx, menu_id);

    // 6) Clique no corpo da linha (fora dos botões) seleciona a sessão normalmente.
    let body_pos = egui::pos2(row_rect.left() + 36.0, row_rect.center().y);
    click_at(&ctx, body_pos, 1.20, |ui| {
        draw(ui, &mut app);
    });
    assert_eq!(
        app.store.selected_session,
        Some(sid),
        "clique no corpo da linha seleciona a sessão"
    );
}

#[test]
fn bold_uses_semibold_font_and_strong_ink() {
    let (job, _) = inline_job("**forte** normal", &theme::DARK, theme::FS_READ, theme::DARK.ink);
    let strong_sec = job
        .sections
        .iter()
        .find(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == "forte")
        .expect("seção em negrito presente");
    assert_eq!(
        strong_sec.format.font_id,
        theme::semibold(theme::FS_READ),
        "**negrito** deve trocar para peso semibold"
    );
    assert_eq!(strong_sec.format.color, theme::strong_ink(&theme::DARK));
}

#[test]
fn inline_parser_handles_nested_code_links_strike_escapes_and_unclosed_stars() {
    // Negrito atravessando código inline (`**chame `foo` agora**`).
    let bold_code = inline_spans("**chame `foo` agora**");
    assert_eq!(bold_code.len(), 3);
    assert!(bold_code.iter().all(|s| s.bold), "{bold_code:?}");
    assert!(bold_code[1].code && bold_code[1].text == "foo");

    // Link com código inline e URL com parênteses balanceados.
    let link_code = inline_spans(
        "[`src/app.rs`](https://x.dev/a) e [Rust](https://en.wikipedia.org/wiki/Rust_(lang))",
    );
    assert!(
        link_code
            .iter()
            .any(|s| s.code && s.text == "src/app.rs" && s.link.as_deref() == Some("https://x.dev/a")),
        "{link_code:?}"
    );
    assert!(
        link_code.iter().any(|s| s.text == "Rust"
            && s.link.as_deref() == Some("https://en.wikipedia.org/wiki/Rust_(lang)")),
        "{link_code:?}"
    );

    // Tachado, _itálico_, snake_case protegido, dupla crase, 2 ** 8, escapes e <br>.
    let misc = inline_spans(
        "~~old~~ _lev_ snake_case_var ``a ` b`` 2 ** 8 \\*lit\\* x<br>y",
    );
    assert!(misc.iter().any(|s| s.strike && s.text == "old"), "{misc:?}");
    assert!(misc.iter().any(|s| s.italic && s.text == "lev"), "{misc:?}");
    assert!(
        misc.iter().any(|s| !s.italic && s.text.contains("snake_case_var")),
        "{misc:?}"
    );
    assert!(misc.iter().any(|s| s.code && s.text == "a ` b"), "{misc:?}");
    assert!(
        misc.iter().any(|s| !s.bold && s.text.contains("2 ** 8")),
        "{misc:?}"
    );
    assert!(
        misc.iter().any(|s| !s.italic && s.text.contains("*lit*")),
        "{misc:?}"
    );
    assert!(misc.iter().any(|s| s.text.contains("x\ny")), "{misc:?}");
}

#[test]
fn markdown_blocks_parse_h1_to_h6_fences_tables_tabs_and_callouts() {
    let src = "\
# H1 `code`
#### H4 **keep**

````md
```rs
let a = 1;
```
````

~~~sh
echo oi
~~~

| Tipo | Valor | Qtde |
| :--- | :---: | ---: |
| `a | b` | centro | 42 |

- raiz
\t- tab filho
+ [ ] tarefa aberta
+ [x] tarefa feita

> [!WARNING]
> Cuidado com **isto**.
";
    let blocks = md_blocks(src);
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Heading { level: 1, text } if text == "H1 `code`"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Heading { level: 4, text } if text == "H4 **keep**"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Code { lang, text } if lang == "md" && text.contains("```rs")
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Code { lang, text } if lang == "sh" && text == "echo oi"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Table { header: true, align, rows }
            if align == &[TableAlign::Left, TableAlign::Center, TableAlign::Right]
                && rows[1] == vec!["`a | b`", "centro", "42"]
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Item { level, text, .. } if *level >= 2 && text == "tab filho"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Check { done: false, text, .. } if text == "tarefa aberta"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Check { done: true, text, .. } if text == "tarefa feita"
    )));
    assert!(blocks.iter().any(|b| matches!(
        b,
        MdBlock::Quote { callout: Some(CalloutKind::Warning), text }
            if text == "Cuidado com **isto**."
    )));

    // find_stable_md_split não corta no meio de cerca de 4 crases contendo ``` internos.
    let split = find_stable_md_split(src);
    let mut combined = md_blocks(&src[..split]);
    combined.extend(md_blocks(&src[split..]));
    assert_eq!(combined, blocks);
}

#[test]
fn cached_mono_cell_separates_font_sizes() {
    let ctx = headless();
    let mut widths = (0.0f32, 0.0f32);
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        let ppp = ui.ctx().pixels_per_point().to_bits();
        let zoom = ui.ctx().zoom_factor().to_bits();
        let w_big = cached_mono_cell(ui.painter(), FontId::monospace(theme::MONO), ppp, zoom);
        let w_small =
            cached_mono_cell(ui.painter(), FontId::monospace(theme::MONO_SMALL), ppp, zoom);
        widths = (w_big, w_small);
    });
    out.textures_delta.clear();
    assert!(
        widths.0 > widths.1,
        "MONO ({}) deve ser mais largo que MONO_SMALL ({})",
        widths.0,
        widths.1
    );
}

#[test]
fn code_tokens_highlight_diff_json_keys_and_multiline_strings() {
    let diff = "@@ -1,2 +1,2 @@\n-old\n+new\n";
    let dtoks = code_tokens("diff", diff);
    assert!(dtoks.iter().any(|(_, t)| *t == Tok::Hunk));
    assert!(dtoks.iter().any(|(_, t)| *t == Tok::Del));
    assert!(dtoks.iter().any(|(_, t)| *t == Tok::Add));

    let json = r#"{"chave": "valor"}"#;
    let jtoks = code_tokens("json", json);
    assert!(jtoks.iter().any(|(r, t)| &json[r.clone()] == "\"chave\"" && *t == Tok::Type));
    assert!(jtoks.iter().any(|(r, t)| &json[r.clone()] == "\"valor\"" && *t == Tok::Str));

    let ts = "const s = `linha 1\nlinha 2`;";
    let ttoks = code_tokens("ts", ts);
    assert!(ttoks.iter().any(|(r, t)| *t == Tok::Str && ts[r.clone()].contains("linha 2")));
}

#[test]
fn streaming_tail_sanitizer_hides_incomplete_markdown_tokens() {
    assert_eq!(sanitize_streaming_tail("Veja:\n##"), "Veja:\n");
    assert_eq!(sanitize_streaming_tail("Veja **"), "Veja ");
    assert_eq!(sanitize_streaming_tail("Veja **ok**"), "Veja **ok**");
    assert_eq!(
        sanitize_streaming_tail("Abra [doc](https://ex"),
        "Abra "
    );
    assert_eq!(
        sanitize_streaming_tail("Abra [doc](https://ex.dev)"),
        "Abra [doc](https://ex.dev)"
    );
}

#[test]
fn find_match_rects_handles_unicode_length_changes() {
    let ctx = headless();
    let mut hits = 0usize;
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        // `İ` (U+0130) expande de 2 bytes para 3 bytes em `.to_lowercase()`.
        let job = egui::text::LayoutJob::simple(
            "İstanbul alvo fim".into(),
            FontId::proportional(theme::FS_READ),
            theme::DARK.ink,
            400.0,
        );
        let galley = ui.painter().layout_job(job);
        hits = find_match_rects(&galley, "alvo").len();
    });
    out.textures_delta.clear();
    assert_eq!(hits, 1, "busca deve achar ocorrência mesmo após `İ`");
}

#[test]
fn markdown_inline_handles_escaped_utf8_and_unclosed_delimiters_in_linear_time() {
    let ctx = headless();
    let t0 = Instant::now();
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        let p = theme::DARK;
        // Escapes seguidos de caractere UTF-8 multibyte não podem causar panic ao fatiar.
        for sample in [
            r"**\é** e *\ç* e ~~\ã~~",
            r"[\é](https://ex.dev/ação)",
            r"texto com **\🚀** e *\🔥*",
        ] {
            md_text(ui, sample, &p, p.ink);
        }
        // Sequência longa de delimitadores sem fechamento deve rodar em tempo linear (sem O(N^2)).
        let unclosed = format!("{} {} {}", "*".repeat(1500), "`".repeat(1500), "~~".repeat(800));
        md_text(ui, &unclosed, &p, p.ink);
    });
    out.textures_delta.clear();
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "renderização de delimitadores sem fechamento demorou {:?}",
        t0.elapsed()
    );
}

#[test]
fn smart_step_groups_does_not_merge_distinct_file_edits() {
    let make_edit = |id: &str, path: &str| Msg::Tool {
        id: id.into(),
        name: "edit".into(),
        input: format!(r#"{{"path":"{path}"}}"#),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 0,
        ended_ms: 0,
    };
    let steps = vec![
        make_edit("1", "src/a.rs"),
        make_edit("2", "src/a.rs"),
        make_edit("3", "src/b.rs"),
    ];
    let hidden = vec![false; steps.len()];
    let groups = smart_step_groups(&steps, &hidden, |_, _, input| {
        if input.contains("src/a.rs") {
            Some("src/a.rs".into())
        } else {
            Some("src/b.rs".into())
        }
    });
    assert_eq!(groups.len(), 1, "edição em src/b.rs não pode se fundir ao grupo de src/a.rs");
    assert!(matches!(
        &groups[0],
        (0, SmartGroup::SameFileEdit { file, len: 2 }) if file == "src/a.rs"
    ));
}

#[test]
fn new_session_in_isolates_drafts_per_project() {
    let (mut app, p1, _) = app_with(AgentKind::Slim, Autonomy::Edit);
    let p2 = app.store.add_project("P2", PathBuf::from("/p2"), AgentKind::Slim, Autonomy::Edit);

    app.new_session_in(p1);
    app.composer = "rascunho projeto 1".into();

    app.new_session_in(p2);
    assert!(app.composer.is_empty(), "projeto 2 deve começar com rascunho limpo");
    app.composer = "rascunho projeto 2".into();

    app.new_session_in(p1);
    assert_eq!(app.composer, "rascunho projeto 1");

    app.new_session_in(p2);
    assert_eq!(app.composer, "rascunho projeto 2");
}

#[test]
fn forked_session_spend_msg_offset_avoids_double_counting_and_sync_saved_queues_bumps_rev() {
    let (mut app, pid, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.messages.push(Msg::Status {
            text: "Concluído: 1.000 tokens de entrada, 500 de saída".into(),
            is_error: false,
            at_ms: 100,
        });
        s.messages.push(Msg::Status {
            text: "Concluído: 400 tokens de entrada, 100 de saída".into(),
            is_error: false,
            at_ms: 200,
        });
        // Primeira mensagem foi herdada do fork: só a segunda entra no gasto da sessão filha.
        s.spend_msg_offset = 1;
        s.rev += 1;
    }
    let (tokens, _) = app.session_spend(sid);
    assert_eq!(tokens, 500, "gasto herdado antes de spend_msg_offset não pode ser somado");

    // sync_saved_queues deve incrementar s.rev para o salvamento incremental gravar a fila.
    let rev_before = app.store.session(sid).unwrap().rev;
    app.enqueue(sid, "proxima mensagem".into());
    app.sync_saved_queues();
    let s = app.store.session(sid).unwrap();
    assert_eq!(s.queued, vec!["proxima mensagem"]);
    assert!(
        s.rev > rev_before,
        "sync_saved_queues deve incrementar s.rev quando a fila muda"
    );
    let _ = pid;
}

#[test]
fn edit_project_clears_stale_run_state_and_remove_project_clears_active_session_draft() {
    let ctx = headless();
    ctx.enable_accesskit();

    let dir_a = crate::util::TestDir::new("edit-proj-a");
    let dir_b = crate::util::TestDir::new("edit-proj-b");
    let mut st = Store::default();
    let pid = st.add_project("A", dir_a.path().to_path_buf(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);

    // Popula estado transitório da execução (closing, asks, recover, live_tail, watch, always).
    let (h, _tx) = crate::slim::scripted_run();
    app.closing.insert(sid, (h, Some(Instant::now())));
    app.asks.insert(
        sid,
        PendingAsk {
            id: "ask-1".into(),
            kind: AskKind::Approval,
            text: "Executar ls?".into(),
            options: vec![],
            draft: String::new(),
        },
    );
    app.recover.insert(
        sid,
        Recover {
            kind: crate::slim::Recovery::Repair,
            resend: None,
            confirm: false,
            rx: None,
        },
    );
    app.live_tail.insert(sid, vec!["tail".into()]);
    app.watch.insert(sid, Watch::new(0.0));
    app.always.insert((sid, "bash:ls".into()));

    // Abre Dialog::EditProject mudando a pasta de dir_a para dir_b e clica em "Salvar".
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: "A".into(),
        path: dir_b.path().display().to_string(),
        agent: AgentKind::Slim,
        model: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    let _ = run_frame(&ctx, 0.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.5, |ui| app.dialogs(ui.ctx()));
    let save_bounds = out
        .platform_output
        .accesskit_update
        .expect("accesskit")
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button)
        .and_then(|(_, n)| n.bounds())
        .expect("botão Salvar");
    let save_pos = egui::pos2(
        ((save_bounds.x0 + save_bounds.x1) * 0.5) as f32,
        ((save_bounds.y0 + save_bounds.y1) * 0.5) as f32,
    );
    click_at(&ctx, save_pos, 0.6, |ui| app.dialogs(ui.ctx()));

    assert!(!app.closing.contains_key(&sid), "EditProject deve limpar closing");
    assert!(!app.asks.contains_key(&sid), "EditProject deve limpar asks");
    assert!(!app.recover.contains_key(&sid), "EditProject deve limpar recover");
    assert!(!app.live_tail.contains_key(&sid), "EditProject deve limpar live_tail");
    assert!(!app.watch.contains_key(&sid), "EditProject deve limpar watch");
    assert!(app.always.is_empty(), "EditProject deve limpar always");

    // Agora testa Dialog::RemoveProject com uma sessão do projeto aberta e rascunho no composer.
    app.view_key = Some(Some(sid));
    app.view_project = Some(pid);
    app.composer = "rascunho da sessao removida".into();
    app.dlg.dialog = Some(Dialog::RemoveProject { id: pid });
    let _ = run_frame(&ctx, 1.0, |ui| app.dialogs(ui.ctx()));
    let out2 = run_frame(&ctx, 1.5, |ui| app.dialogs(ui.ctx()));
    let rm_bounds = out2
        .platform_output
        .accesskit_update
        .expect("accesskit")
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Remover") && n.role() == egui::accesskit::Role::Button)
        .and_then(|(_, n)| n.bounds())
        .expect("botão Remover");
    let rm_pos = egui::pos2(
        ((rm_bounds.x0 + rm_bounds.x1) * 0.5) as f32,
        ((rm_bounds.y0 + rm_bounds.y1) * 0.5) as f32,
    );
    click_at(&ctx, rm_pos, 1.6, |ui| app.dialogs(ui.ctx()));

    assert!(app.composer.is_empty(), "RemoveProject deve limpar composer da sessão ativa do projeto");
    assert!(app.view_key.is_none(), "RemoveProject deve limpar view_key");
    assert!(app.view_project.is_none(), "RemoveProject deve limpar view_project");
}

#[test]
fn rewind_turn_dialog_refuses_when_session_is_closing() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("sess-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
    }
    let (h, _tx) = crate::slim::scripted_run();
    app.closing.insert(sid, (h, Some(Instant::now())));
    app.dlg.dialog = Some(Dialog::RewindTurn {
        sid,
        msg_idx: 0,
        first_seq: 1,
        prompt: "oi".into(),
        has_checkpoint: false,
        restore_files: false,
        preview: None,
        error: String::new(),
    });
    let _ = run_frame(&ctx, 0.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.5, |ui| app.dialogs(ui.ctx()));
    let btn = out
        .platform_output
        .accesskit_update
        .expect("accesskit")
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Voltar") && n.role() == egui::accesskit::Role::Button)
        .and_then(|(_, n)| n.bounds())
        .expect("botão Voltar");
    let pos = egui::pos2(((btn.x0 + btn.x1) * 0.5) as f32, ((btn.y0 + btn.y1) * 0.5) as f32);
    click_at(&ctx, pos, 0.6, |ui| app.dialogs(ui.ctx()));

    match app.dlg.dialog.as_ref() {
        Some(Dialog::RewindTurn { error, .. }) => {
            assert!(
                error.contains("execução em andamento"),
                "RewindTurn deve recusar enquanto sessão está em closing: {error:?}"
            );
        }
        other => panic!("esperava diálogo RewindTurn aberto com erro, veio: {}", other.is_some()),
    }
}
