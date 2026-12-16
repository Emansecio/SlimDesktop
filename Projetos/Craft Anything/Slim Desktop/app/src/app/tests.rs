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

pub(super) fn key_ev(key: Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

pub(super) fn run_frame(
    ctx: &egui::Context,
    t: f64,
    f: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut out = ctx.run_ui(input(t, vec![]), f);
    out.textures_delta.clear();
    out
}

pub(super) fn click_at(
    ctx: &egui::Context,
    pos: egui::Pos2,
    t: f64,
    mut f: impl FnMut(&mut egui::Ui),
) {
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
        (r.kind, r.resend.as_deref(), r.confirm, !r.rx.is_busy()),
        (Recovery::Repair, Some("a pergunta"), false, true)
    );
    assert!(!app.busy(sid));
    // Recuperada: a mensagem que não foi vai de novo.
    let (ok, rx) = std::sync::mpsc::channel();
    app.recover.get_mut(&sid).unwrap().rx.set_rx(rx);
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
    app.recover.get_mut(&sid).unwrap().rx.set_rx(rx);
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
        matches!(app.dlg.dialog, Some(Dialog::CloseApp { jobs, .. }) if jobs >= 2),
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
    assert_eq!(j.status, "falhou");
    assert_eq!(j.exit_code.as_deref(), Some("exit 1"));
    assert_eq!(j.duration.as_deref(), Some("4 s"));
    assert!(!j.canceled);

    let j = job_notice("shell-15 · falhou · exit 2 · 776ms").expect("aviso em ms");
    assert_eq!(
        (
            j.id,
            j.status.as_str(),
            j.exit_code.as_deref(),
            j.duration.as_deref(),
            j.secs,
            j.failed
        ),
        (
            "shell-15",
            "falhou",
            Some("exit 2"),
            Some("776 ms"),
            None,
            true
        )
    );

    let j = job_notice("shell-13 · cancelado · 38s").expect("cancelado com tempo");
    assert_eq!(
        (
            j.id,
            j.status.as_str(),
            j.duration.as_deref(),
            j.secs,
            j.failed,
            j.canceled
        ),
        ("shell-13", "cancelado", Some("38 s"), Some(38), false, true)
    );

    let j = job_notice(" shell-7 · cancelado ").expect("sem tempo");
    assert_eq!(
        (
            j.outcome.as_str(),
            j.secs,
            j.failed,
            j.canceled,
            j.duration.as_deref()
        ),
        ("cancelado", None, false, true, None)
    );
    assert!(job_notice("shell-9 · perdido · 12s").is_some_and(|j| j.failed && j.secs == Some(12)));

    let tool_msg = Msg::Tool {
        id: "1".into(),
        name: "Read".into(),
        input: "{}".into(),
        output: Some("ok".into()),
        is_error: false,
        started_ms: 1,
        ended_ms: 2,
    };
    let job_msg = Msg::Status {
        text: "shell-15 · falhou · exit 2 · 776ms".into(),
        is_error: false,
        at_ms: 3,
    };
    let done_msg = Msg::Status {
        text: "Concluído".into(),
        is_error: false,
        at_ms: 4,
    };
    assert!(is_work_item(&tool_msg));
    assert!(is_work_item(&job_msg));
    assert!(!is_work_item(&done_msg));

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
    for g in ["+", "−", "↩", "↓", "↑", "swarm"] {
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
        (p.highlight, p.control_border, p.ink)
    );
    // `disabled_solid` preserva contraste >= 4.5:1 sobre `raised` em claro e escuro.
    for pal in [theme::LIGHT, theme::DARK] {
        let (fill, _, fg) = disabled_solid(&pal);
        let a_bg = f32::from(fill.a()) / 255.0;
        let bg = Color32::from_rgb(
            (f32::from(fill.r()) + f32::from(pal.raised.r()) * (1.0 - a_bg)).round() as u8,
            (f32::from(fill.g()) + f32::from(pal.raised.g()) * (1.0 - a_bg)).round() as u8,
            (f32::from(fill.b()) + f32::from(pal.raised.b()) * (1.0 - a_bg)).round() as u8,
        );
        let a_fg = f32::from(fg.a()) / 255.0;
        let solid_fg = Color32::from_rgb(
            (f32::from(fg.r()) + f32::from(bg.r()) * (1.0 - a_fg)).round() as u8,
            (f32::from(fg.g()) + f32::from(bg.g()) * (1.0 - a_fg)).round() as u8,
            (f32::from(fg.b()) + f32::from(bg.b()) * (1.0 - a_fg)).round() as u8,
        );
        let lin = |u: u8| {
            let s = f32::from(u) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        let lum = |c: Color32| 0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b());
        let (l1, l2) = (lum(solid_fg), lum(bg));
        let ratio = (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05);
        assert!(
            ratio >= 4.5,
            "disabled_solid < 4.5 ({ratio:.2}) para dark={}",
            pal.dark
        );
    }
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
    // Testes não conferem pixels de glifos: sem hinting e sem as 4 variantes de subpixel, a
    // rasterização do atlas de cada contexto novo cai muito.
    ctx.global_style_mut(|s| {
        s.visuals.text_options.font_hinting = false;
        s.visuals.text_options.subpixel_binning = false;
    });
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
fn full_access_highlights_risk_with_warning_icon() {
    // Acesso total destaca o cadeado aberto em `warning`, diferenciando-o dos modos regulares.
    assert_eq!(
        mode_icon(Autonomy::Full, &theme::DARK),
        ("lock-open", theme::DARK.warning)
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
    let probe = egui::Context::default();
    theme::apply(&probe, &theme::DARK);
    assert!(
        probe.global_style().visuals.text_options.subpixel_binning,
        "subpixel binning deve ficar ligado para kerning regular do Inter"
    );
    let ctx = headless();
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
        app.ui_state(sid).map_or(0, |u| u.jobs_dismissed.len()),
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
        (egui::pos2(185.0, 50.0), egui::pos2(158.0, 50.0))
    );
    let [e0, e1, e2] = edge_actions_n::<3>(egui::pos2(200.0, 50.0));
    assert_eq!((e0, e1), (edge, beside));
    assert_eq!(e2.center(), egui::pos2(131.0, 50.0));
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
        app.store.session(sid).unwrap().waiting.as_deref(),
        Some("esperando o anterior")
    );
    assert_eq!(app.store.session(sid).unwrap().queued, ["um", "/revisar"]);
    assert!(app.store.session(other).unwrap().waiting.is_none());
    assert!(app.store.session(other).unwrap().queued.is_empty());
    app.save.dirty = false;
    app.sync_saved_queues();
    assert!(!app.save.dirty, "sem mudança, nada a salvar");
    // Guardada no arquivo: volta igual; a conversa sem fila não grava os campos.
    let json = serde_json::to_string(&app.store).unwrap();
    assert_eq!(json.matches("\"waiting\"").count(), 1, "{json}");
    assert_eq!(json.matches("\"queued\"").count(), 1, "{json}");
    let saved: Store = serde_json::from_str(&json).unwrap();
    // O app reabre: a fila volta pausada e a conversa diz por quê.
    let reopened = App::new(saved, None, None);
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("esperando o anterior")
    );
    assert_eq!(reopened.queued[&sid], ["um", "/revisar"]);
    assert!(
        reopened.queue_held.contains(&sid)
            && !reopened.waiting_held.contains_key(&other)
            && !reopened.queued.contains_key(&other)
    );
    assert!(reopened.store.session(sid).unwrap().messages.iter().any(|m| matches!(m, Msg::Status { text, is_error: false, .. } if text.starts_with("A fila desta conversa voltou pausada (3 mensagens)"))));
    assert!(reopened.store.session(other).unwrap().messages.is_empty());
    // A fila esvaziou: some do arquivo.
    app.waiting.clear();
    app.queued.clear();
    app.sync_saved_queues();
    assert!(
        app.save.dirty
            && app.store.session(sid).unwrap().waiting.is_none()
            && app.store.session(sid).unwrap().queued.is_empty()
    );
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
    // A linha da sessão cresce por ROW_ANIM_S em relógio de parede; em teste ela já nasce crescida
    // para quadros ociosos não pedirem repintura só por causa dessa animação.
    if let Some(s) = st.session_mut(sid) {
        s.created_ms = s.created_ms.saturating_sub(10_000);
    }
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
        vec![0, 1, 2],
        "sem diferenciar maiúsculas, incluindo passos"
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
    {
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("sess-swarm".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.swarm = Some(store::SwarmLink::new(
            "s1",
            "coordenador",
            Default::default(),
        ));
    }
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
fn project_collapse_keeps_rows_visible_while_closing_and_skips_when_settled() {
    let ctx = headless();
    let id = Id::unique("teste-proj-collapse");
    let mut rendered = 0usize;

    let step = |t: f64, open: bool, rendered: &mut usize| -> bool {
        let mut active = false;
        ctx.run_ui(input(t, Vec::new()), |ui| {
            ui.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
            active = is_collapse_active(ui.ctx(), id);
            eased_collapse(ui, id, open, |ui| {
                *rendered += 1;
                ui.allocate_exact_size(Vec2::new(200.0, 60.0), Sense::hover());
            });
        })
        .textures_delta
        .clear();
        active
    };

    assert!(!step(0.0, false, &mut rendered));
    assert_eq!(rendered, 0, "fechado inicialmente nunca desenha o corpo");

    step(0.05, true, &mut rendered);
    step(0.10, true, &mut rendered);
    let before_close = rendered;

    // Ao recolher, continua desenhando durante os 180 ms de fechamento para não deixar vazio.
    assert!(step(0.30, false, &mut rendered));
    assert!(step(0.35, false, &mut rendered));
    assert!(rendered > before_close);

    // Depois que termina, recolher volta a pular o corpo por completo.
    step(0.60, false, &mut rendered);
    let settled = rendered;
    assert!(!step(0.65, false, &mut rendered));
    assert_eq!(rendered, settled);
}

#[test]
fn view_t_snaps_immediately_when_reduce_motion_is_enabled() {
    let ctx = headless();
    let mut st = Store::default();
    st.settings.reduce_motion = true;
    let mut app = App::new(st, None, None);
    app.view_since = 1.0;
    let mut t_val = 0.0;
    ctx.run_ui(input(1.0, Vec::new()), |ui| {
        t_val = app.view_t(ui.ctx());
    })
    .textures_delta
    .clear();
    assert_eq!(t_val, 1.0);
}

#[test]
fn swarm_live_pulse_uses_anim_tick_cadence() {
    let ctx = headless();
    for step in 0..3 {
        let mut out = ctx.run_ui(input(step as f64 * 0.05, Vec::new()), |_ui| {});
        out.textures_delta.clear();
    }

    ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
    let mut out = ctx.run_ui(input(0.20, Vec::new()), |ui| {
        super::swarm_panel::paint_live_pulse(
            ui,
            ui.painter(),
            egui::pos2(20.0, 20.0),
            4.0,
            theme::DARK.accent,
        );
    });
    out.textures_delta.clear();
    assert_eq!(
        out.viewport_output.values().next().map(|v| v.repaint_delay),
        Some(Duration::MAX)
    );

    ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
    let mut focused_in = input(0.25, Vec::new());
    focused_in.focused = true;
    let mut out = ctx.run_ui(focused_in, |ui| {
        super::swarm_panel::paint_live_pulse(
            ui,
            ui.painter(),
            egui::pos2(20.0, 20.0),
            4.0,
            theme::DARK.accent,
        );
    });
    out.textures_delta.clear();
    let delay_focused = out
        .viewport_output
        .values()
        .next()
        .map(|v| v.repaint_delay)
        .unwrap_or(Duration::MAX);
    assert!(delay_focused <= Duration::from_millis(20));

    let mut unfocused_in = input(0.30, Vec::new());
    unfocused_in.focused = false;
    let mut out = ctx.run_ui(unfocused_in, |ui| {
        super::swarm_panel::paint_live_pulse(
            ui,
            ui.painter(),
            egui::pos2(20.0, 20.0),
            4.0,
            theme::DARK.accent,
        );
    });
    out.textures_delta.clear();
    let delay_unfocused = out
        .viewport_output
        .values()
        .next()
        .map(|v| v.repaint_delay)
        .unwrap_or(Duration::ZERO);
    assert!(delay_unfocused >= Duration::from_millis(80));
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
    assert!(app.ui_state(s1).and_then(|u| u.mode_hint).is_none());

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
        app.ui_state(s1).and_then(|u| u.mode_hint),
        Some(ModeTransitionHint {
            from: Autonomy::Code,
            to: Autonomy::Full
        })
    );
    app.set_autonomy(Some(s1), pid, Autonomy::Code);
    assert!(
        app.ui_state(s1).and_then(|u| u.mode_hint).is_none(),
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
    assert!(app.ui_state(new_sid).is_some_and(|u| u.handoff.is_some()));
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
fn readonly_codemode_cell_does_not_invalidate_workspace_or_dirty_on_step_start() {
    let (mut app, sid, dir) = mock_app("codemode-readonly-ws");
    let pid = app.store.session(sid).unwrap().project_id;
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);

    let seed_caches = |app: &mut App| {
        app.ws.project = Some(pid);
        app.ws.dir = Some(dir.clone());
        app.ws
            .tree
            .dir_cache
            .insert(dir.clone(), (std::sync::Arc::from([]), 0));
        app.ws.tree.all_files_stale = false;
        app.ws.changes.at = Some(Instant::now());
        app.ws.preview.reload_at = Some(Instant::now());
    };
    seed_caches(&mut app);

    // Início da célula CodeMode (top-level).
    tx.send(AgentEvent::ToolStart {
        id: "code-1".into(),
        name: "codemode".into(),
        input: "await slim.readMany(...)".into(),
    })
    .unwrap();
    app.pump();
    assert!(app.save.dirty, "início de célula top-level suja save");

    // Reseta dirty/last_save: ToolSource e passos internos ToolStart não devem invalidar caches nem sujar save.
    app.save.dirty = false;
    app.save.last_save = Instant::now();
    tx.send(AgentEvent::ToolSource {
        id: "code-1".into(),
        input: "const xs = await slim.readMany(['a.rs', 'b.rs']); return xs;".into(),
    })
    .unwrap();
    app.pump();
    assert!(!app.save.dirty, "ToolSource não deve sujar save");
    assert!(
        !app.ws.tree.dir_cache.is_empty()
            && !app.ws.tree.all_files_stale
            && app.ws.changes.at.is_some()
            && app.ws.preview.reload_at.is_some(),
        "ToolSource somente leitura não pode invalidar caches de árvore/git/preview"
    );
    assert!(matches!(
        app.store.session(sid).unwrap().messages.last(),
        Some(Msg::Tool { id, input, .. })
            if id == "code-1" && input.contains("slim.readMany")
    ));

    // Rajada de ToolStepStarted (passos filhos) dentro da célula aberta não suja save nem invalida workspace.
    for (idx, name) in [(1, "read"), (2, "readMany"), (3, "grepIndex"), (4, "stat")] {
        tx.send(AgentEvent::ToolStart {
            id: format!("b1:code-1:{idx}"),
            name: name.into(),
            input: "{}".into(),
        })
        .unwrap();
    }
    app.pump();
    assert!(
        !app.save.dirty,
        "ToolStepStarted transitório dentro de célula aberta não deve sujar save"
    );
    assert!(
        !app.ws.tree.dir_cache.is_empty()
            && !app.ws.tree.all_files_stale
            && app.ws.changes.at.is_some()
            && app.ws.preview.reload_at.is_some(),
        "ToolStepStarted não pode invalidar caches do workspace"
    );

    // Fallback por intervalo: após SAVE_EVERY_RUNNING, passo transitório ainda marca dirty.
    app.save.last_save = Instant::now() - SAVE_EVERY_RUNNING - Duration::from_secs(1);
    tx.send(AgentEvent::ToolStart {
        id: "b1:code-1:5".into(),
        name: "outlineMany".into(),
        input: "{}".into(),
    })
    .unwrap();
    app.pump();
    assert!(app.save.dirty, "intervalo de throttle deve marcar dirty");

    // Conclusão dos passos somente leitura e da própria célula: marca dirty, mas preserva caches do workspace.
    app.save.dirty = false;
    app.save.last_save = Instant::now();
    for idx in 1..=5 {
        tx.send(AgentEvent::ToolEnd {
            id: format!("b1:code-1:{idx}"),
            output: "ok".into(),
            is_error: false,
        })
        .unwrap();
    }
    tx.send(AgentEvent::ToolEnd {
        id: "code-1".into(),
        output: "{}".into(),
        is_error: false,
    })
    .unwrap();
    app.pump();
    assert!(app.save.dirty, "conclusão de ferramenta deve marcar dirty");
    assert!(
        !app.ws.tree.dir_cache.is_empty()
            && !app.ws.tree.all_files_stale
            && app.ws.changes.at.is_some()
            && app.ws.preview.reload_at.is_some(),
        "célula CodeMode 100% somente leitura nunca deve invalidar caches do workspace"
    );

    // Edição real (ToolDiff -> AgentEvent::ToolInput) continua invalidando árvore/git/preview imediatamente.
    tx.send(AgentEvent::ToolStart {
        id: "code-2".into(),
        name: "codemode".into(),
        input: "await slim.patch(...)".into(),
    })
    .unwrap();
    tx.send(AgentEvent::ToolStart {
        id: "b2:code-2:1".into(),
        name: "patch".into(),
        input: "{}".into(),
    })
    .unwrap();
    tx.send(AgentEvent::ToolInput {
        id: "b2:code-2:1".into(),
        input: r#"{"path":"src/a.rs","added":1,"removed":1}"#.into(),
    })
    .unwrap();
    app.pump();
    assert!(
        app.ws.tree.dir_cache.is_empty()
            && app.ws.tree.all_files_stale
            && app.ws.changes.at.is_none()
            && app.ws.preview.reload_at.is_none(),
        "ToolDiff (ToolInput) deve invalidar caches do workspace imediatamente"
    );

    // Mutação sem diff (ex.: slim.shell) também continua invalidando no ToolEnd.
    seed_caches(&mut app);
    tx.send(AgentEvent::ToolStart {
        id: "b2:code-2:2".into(),
        name: "shell".into(),
        input: r#"{"command":"touch x"}"#.into(),
    })
    .unwrap();
    tx.send(AgentEvent::ToolEnd {
        id: "b2:code-2:2".into(),
        output: "ok".into(),
        is_error: false,
    })
    .unwrap();
    app.pump();
    assert!(
        app.ws.tree.dir_cache.is_empty()
            && app.ws.tree.all_files_stale
            && app.ws.changes.at.is_none()
            && app.ws.preview.reload_at.is_none(),
        "ToolEnd de ferramenta mutável (shell) deve invalidar caches imediatamente"
    );

    let _ = std::fs::remove_dir_all(dir);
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
    ctx.run_ui(
        input(0.05, vec![egui::Event::PointerMoved(pin.center())]),
        |ui| {
            draw(ui, &mut app);
        },
    )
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
    assert!(
        !app.store.session(sid).unwrap().pinned,
        "segundo clique desafixa"
    );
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
    let (job, _) = inline_job(
        "**forte** normal",
        &theme::DARK,
        theme::FS_READ,
        theme::DARK.ink,
    );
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
        link_code.iter().any(|s| s.code
            && s.text == "src/app.rs"
            && s.link.as_deref() == Some("https://x.dev/a")),
        "{link_code:?}"
    );
    assert!(
        link_code.iter().any(|s| s.text == "Rust"
            && s.link.as_deref() == Some("https://en.wikipedia.org/wiki/Rust_(lang)")),
        "{link_code:?}"
    );

    // Tachado, _itálico_, snake_case protegido, dupla crase, 2 ** 8, escapes e <br>.
    let misc = inline_spans("~~old~~ _lev_ snake_case_var ``a ` b`` 2 ** 8 \\*lit\\* x<br>y");
    assert!(misc.iter().any(|s| s.strike && s.text == "old"), "{misc:?}");
    assert!(misc.iter().any(|s| s.italic && s.text == "lev"), "{misc:?}");
    assert!(
        misc.iter()
            .any(|s| !s.italic && s.text.contains("snake_case_var")),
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
        let w_small = cached_mono_cell(
            ui.painter(),
            FontId::monospace(theme::MONO_SMALL),
            ppp,
            zoom,
        );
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
    assert!(
        jtoks
            .iter()
            .any(|(r, t)| &json[r.clone()] == "\"chave\"" && *t == Tok::Type)
    );
    assert!(
        jtoks
            .iter()
            .any(|(r, t)| &json[r.clone()] == "\"valor\"" && *t == Tok::Str)
    );

    let ts = "const s = `linha 1\nlinha 2`;";
    let ttoks = code_tokens("ts", ts);
    assert!(
        ttoks
            .iter()
            .any(|(r, t)| *t == Tok::Str && ts[r.clone()].contains("linha 2"))
    );
}

#[test]
fn streaming_tail_sanitizer_hides_incomplete_markdown_tokens() {
    assert_eq!(sanitize_streaming_tail("Veja:\n##"), "Veja:\n");
    assert_eq!(sanitize_streaming_tail("Veja **"), "Veja ");
    assert_eq!(sanitize_streaming_tail("Veja **ok**"), "Veja **ok**");
    assert_eq!(sanitize_streaming_tail("Abra [doc](https://ex"), "Abra ");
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
        let unclosed = format!(
            "{} {} {}",
            "*".repeat(1500),
            "`".repeat(1500),
            "~~".repeat(800)
        );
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
    assert_eq!(
        groups.len(),
        1,
        "edição em src/b.rs não pode se fundir ao grupo de src/a.rs"
    );
    assert!(matches!(
        &groups[0],
        (0, SmartGroup::SameFileEdit { file, len: 2 }) if file == "src/a.rs"
    ));
}

#[test]
fn new_session_in_isolates_drafts_per_project() {
    let (mut app, p1, _) = app_with(AgentKind::Slim, Autonomy::Edit);
    let p2 = app
        .store
        .add_project("P2", PathBuf::from("/p2"), AgentKind::Slim, Autonomy::Edit);

    app.new_session_in(p1);
    app.composer = "rascunho projeto 1".into();

    app.new_session_in(p2);
    assert!(
        app.composer.is_empty(),
        "projeto 2 deve começar com rascunho limpo"
    );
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
    assert_eq!(
        tokens, 500,
        "gasto herdado antes de spend_msg_offset não pode ser somado"
    );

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
    let pid = st.add_project(
        "A",
        dir_a.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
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
            rx: bg::BgSlot::default(),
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
        provider: String::new(),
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

    assert!(
        !app.closing.contains_key(&sid),
        "EditProject deve limpar closing"
    );
    assert!(!app.asks.contains_key(&sid), "EditProject deve limpar asks");
    assert!(
        !app.recover.contains_key(&sid),
        "EditProject deve limpar recover"
    );
    assert!(
        !app.live_tail.contains_key(&sid),
        "EditProject deve limpar live_tail"
    );
    assert!(
        !app.watch.contains_key(&sid),
        "EditProject deve limpar watch"
    );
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

    assert!(
        app.composer.is_empty(),
        "RemoveProject deve limpar composer da sessão ativa do projeto"
    );
    assert!(app.view_key.is_none(), "RemoveProject deve limpar view_key");
    assert!(
        app.view_project.is_none(),
        "RemoveProject deve limpar view_project"
    );
}

#[test]
fn edit_project_path_change_tears_down_worktree_lane_and_agent_only_preserves_it() {
    let dir = crate::util::TestDir::new("edit-proj-lane");
    let git = |cwd: &Path, args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .output()
                .unwrap()
                .status
                .success(),
            "git {args:?}"
        );
    };
    let dir_a = dir.path().join("repo-a");
    let dir_b = dir.path().join("repo-b");
    for repo in [&dir_a, &dir_b] {
        std::fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "seed\n").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", "seed"]);
    }

    let mut st = Store::default();
    let pid = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.lanes.root = Some(dir.path().join("lanes"));
    app.accounts.connected[crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] =
        true;
    app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
    app.accounts.offline = false;

    app.attach_lane_worktree(sid, "lane").unwrap();
    let wt_root = app
        .store
        .session(sid)
        .unwrap()
        .work
        .as_ref()
        .unwrap()
        .root
        .clone();
    assert!(wt_root.exists());

    let ctx = headless();
    ctx.enable_accesskit();
    let mut t = 0.0;
    let mut click_save = |app: &mut App| {
        t += 0.2;
        let _ = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
        t += 0.2;
        let out = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
        let bounds = out
            .platform_output
            .accesskit_update
            .expect("accesskit")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
            .expect("botão Salvar");
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        t += 0.1;
        click_at(&ctx, pos, t, |ui| app.dialogs(ui.ctx()));
    };

    // 1. Mudar apenas o agente (mesma pasta dir_a) preserva s.work e s.cwd.
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: "A".into(),
        path: dir_a.display().to_string(),
        agent: AgentKind::Mock,
        model: String::new(),
        provider: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    click_save(&mut app);
    {
        let s = app.store.session(sid).unwrap();
        assert!(s.work.is_some(), "trocar só o agente deve preservar s.work");
        assert_eq!(s.cwd.as_ref(), Some(&wt_root));
        assert!(wt_root.exists());
    }

    // 2. Mudar a pasta de dir_a para dir_b desmonta o worktree contra dir_a e limpa s.work/s.cwd.
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: "A".into(),
        path: dir_b.display().to_string(),
        agent: AgentKind::Slim,
        model: String::new(),
        provider: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    click_save(&mut app);

    let s = app.store.session(sid).unwrap();
    assert!(
        s.work.is_none(),
        "s.work deve ser limpo ao trocar pasta do projeto"
    );
    assert!(
        s.cwd.is_none(),
        "s.cwd deve ser limpo ao trocar pasta do projeto"
    );
    assert!(
        !wt_root.exists(),
        "worktree antigo em lanes_root deve ser removido"
    );

    let proj_b = app.store.project(pid).unwrap().clone();
    assert_eq!(app.active_workspace_dir(&proj_b), dir_b);
    let req = app.run_request(sid, "oi".into()).expect("run_request");
    assert_eq!(req.cwd, dir_b);
}

#[test]
fn edit_project_path_or_agent_change_stops_swarm_clears_rings_and_tears_down_swarm_worktrees() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::engine::{Engine, Host};
    use crate::swarm::mentions::COORDINATOR;
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    let dir = crate::util::TestDir::new("edit-proj-swarm");
    let git = |cwd: &Path, args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .output()
                .unwrap()
                .status
                .success(),
            "git {args:?}"
        );
    };
    let dir_a = dir.path().join("repo-a");
    let dir_b = dir.path().join("repo-b");
    for repo in [&dir_a, &dir_b] {
        std::fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "seed\n").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", "seed"]);
    }

    let mut st = Store::default();
    let pid = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
    let coord_sid = st.add_session(pid);
    st.selected_session = Some(coord_sid);
    let mut app = App::new(st, None, None);
    app.swarm.root = dir.path().join("swarms");
    app.accounts.connected[crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] =
        true;
    app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
    app.accounts.offline = false;

    let eng = Engine::create(&app.swarm.root, pid, coord_sid, AgentKind::Slim, "").unwrap();
    let swarm_id = eng.id().to_string();
    app.store.session_mut(coord_sid).unwrap().swarm = Some(store::SwarmLink::new(
        swarm_id.clone(),
        COORDINATOR,
        Role::Coordinator,
    ));
    app.swarm.engines.insert(swarm_id.clone(), eng);

    let worker_spec = MemberSpec {
        name: "worker".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Slim,
        workspace: Workspace::Copy,
        readonly: false,
        with: String::new(),
        channels: Vec::new(),
    };
    let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();

    let guest_spec = MemberSpec {
        name: "guest".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Slim,
        workspace: Workspace::Same,
        readonly: true,
        with: "worker".into(),
        channels: Vec::new(),
    };
    let guest_sid = Host::create_session(&mut app, &swarm_id, &guest_spec, None).unwrap();

    {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        let board = Board::at(&eng.dir);
        for (spec, sid) in [(worker_spec, worker_sid), (guest_spec, guest_sid)] {
            board
                .append(Entry::control(
                    APP,
                    Control::Add {
                        member: MemberSpec {
                            session_id: sid,
                            ..spec
                        },
                    },
                ))
                .unwrap();
        }
        eng.poll(&mut app).unwrap();
        app.swarm.engines.insert(swarm_id.clone(), eng);
    }

    let worker_wt = app.store.session(worker_sid).unwrap().work.clone().unwrap();
    assert!(worker_wt.root.exists());
    assert_eq!(
        app.store.session(guest_sid).unwrap().cwd.as_ref(),
        Some(&worker_wt.cwd)
    );
    assert!(app.store.session(guest_sid).unwrap().work.is_none());

    let ctx = headless();
    ctx.enable_accesskit();
    let mut t = 0.0;
    let mut click_save = |app: &mut App| {
        t += 0.2;
        let _ = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
        t += 0.2;
        let out = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
        let bounds = out
            .platform_output
            .accesskit_update
            .expect("accesskit")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
            .expect("botão Salvar");
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        t += 0.1;
        click_at(&ctx, pos, t, |ui| app.dialogs(ui.ctx()));
    };

    // 1. Mudar apenas o agente (mesma pasta dir_a) para o motor do swarm e limpa rings/halted,
    //    preservando s.work e s.cwd dos membros.
    let (h, _tx) = crate::slim::scripted_run();
    app.runs.insert(worker_sid, h);
    app.swarm.rings.insert(worker_sid, "acorde worker".into());
    app.swarm.rings.insert(coord_sid, "acorde coord".into());
    app.swarm.halted.insert(worker_sid);
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: "A".into(),
        path: dir_a.display().to_string(),
        agent: AgentKind::Mock,
        model: String::new(),
        provider: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    click_save(&mut app);

    assert!(
        app.swarm.engines.get(&swarm_id).unwrap().meta.stopped,
        "trocar agente deve parar o motor ativo do swarm"
    );
    assert!(
        !app.swarm.rings.contains_key(&worker_sid) && !app.swarm.rings.contains_key(&coord_sid),
        "trocar agente deve limpar swarm.rings do projeto"
    );
    assert!(!app.swarm.halted.contains(&worker_sid));
    assert!(app.runs.is_empty());
    app.send_queued();
    app.swarm_pump(&[], true);
    assert!(
        app.runs.is_empty(),
        "send_queued/swarm_pump não podem reacordar swarm parado"
    );
    {
        let w = app.store.session(worker_sid).unwrap();
        assert!(
            w.work.is_some(),
            "trocar só o agente deve preservar s.work do swarm"
        );
        assert_eq!(w.cwd.as_ref(), Some(&worker_wt.cwd));
        assert!(worker_wt.root.exists());
        assert_eq!(
            app.store.session(guest_sid).unwrap().cwd.as_ref(),
            Some(&worker_wt.cwd)
        );
    }

    // 2. Mudar a pasta de dir_a para dir_b para o swarm ativo, limpa rings/halted e desmonta
    //    os worktrees do swarm contra dir_a (limpando s.work e s.cwd de worker e hóspede).
    app.swarm.engines.get_mut(&swarm_id).unwrap().meta.stopped = false;
    let (h2, _tx2) = crate::slim::scripted_run();
    app.runs.insert(coord_sid, h2);
    app.swarm
        .rings
        .insert(worker_sid, "acorde worker em repo-b".into());
    app.swarm.halted.insert(coord_sid);
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: "A".into(),
        path: dir_b.display().to_string(),
        agent: AgentKind::Slim,
        model: String::new(),
        provider: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    click_save(&mut app);

    assert!(
        app.swarm.engines.get(&swarm_id).unwrap().meta.stopped,
        "trocar pasta deve parar o motor ativo do swarm"
    );
    assert!(!app.swarm.rings.contains_key(&worker_sid));
    assert!(!app.swarm.halted.contains(&coord_sid));
    assert!(app.runs.is_empty());
    app.send_queued();
    app.swarm_pump(&[], true);
    assert!(
        app.runs.is_empty(),
        "send_queued/swarm_pump não podem reacordar swarm em repo-b"
    );

    let worker = app.store.session(worker_sid).unwrap();
    assert!(
        worker.work.is_none(),
        "s.work do worker deve ser limpo ao trocar pasta"
    );
    assert!(
        worker.cwd.is_none(),
        "s.cwd do worker deve ser limpo ao trocar pasta"
    );
    let guest = app.store.session(guest_sid).unwrap();
    assert!(guest.work.is_none());
    assert!(
        guest.cwd.is_none(),
        "s.cwd do hóspede deve ser limpo ao trocar pasta"
    );
    assert!(
        !worker_wt.root.exists(),
        "worktree antigo do swarm em repo-a deve ser removido"
    );
    assert!(Host::work_drop(&mut app, worker_sid).is_ok());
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
    let pos = egui::pos2(
        ((btn.x0 + btn.x1) * 0.5) as f32,
        ((btn.y0 + btn.y1) * 0.5) as f32,
    );
    click_at(&ctx, pos, 0.6, |ui| app.dialogs(ui.ctx()));

    match app.dlg.dialog.as_ref() {
        Some(Dialog::RewindTurn { error, .. }) => {
            assert!(
                error.contains("execução em andamento"),
                "RewindTurn deve recusar enquanto sessão está em closing: {error:?}"
            );
        }
        other => panic!(
            "esperava diálogo RewindTurn aberto com erro, veio: {}",
            other.is_some()
        ),
    }
}

#[test]
fn anim_tick_runs_at_60hz_focused_and_10hz_unfocused() {
    let ctx = headless();
    let focused_input = egui::RawInput {
        focused: true,
        ..input(0.0, Vec::new())
    };
    ctx.run_ui(focused_input, |ui| {
        assert_eq!(anim_tick(ui.ctx()), Duration::from_millis(16));
    })
    .textures_delta
    .clear();

    let unfocused_input = egui::RawInput {
        focused: false,
        ..input(0.1, Vec::new())
    };
    ctx.run_ui(unfocused_input, |ui| {
        assert_eq!(anim_tick(ui.ctx()), Duration::from_millis(100));
    })
    .textures_delta
    .clear();
}

#[test]
fn tabular_job_cache_handles_zoom_dpi_and_digitless_strings() {
    let ctx = headless();
    let font_small = FontId::proportional(theme::FS_SMALL);
    let font_large = FontId::proportional(24.0);
    let mut small_w = 0.0;
    let mut large_w = 0.0;
    let mut zoomed_w = 0.0;

    ctx.run_ui(input(0.0, Vec::new()), |ui| {
        let (job_plain, slack_plain) = tabular_job(
            ui.painter(),
            "Sem números aqui",
            &font_small,
            Color32::WHITE,
        );
        assert_eq!(job_plain.sections.len(), 1);
        assert_eq!(slack_plain, 0.0);

        // Duas leituras seguidas aquecem e reutilizam o cache sem mudar as larguras.
        let w11 = tabular_width(ui.painter(), "11", &font_small);
        let w88 = tabular_width(ui.painter(), "88", &font_small);
        assert!((w11 - w88).abs() < 0.1);
        small_w = tabular_width(ui.painter(), "12 s", &font_small);
        large_w = tabular_width(ui.painter(), "12 s", &font_large);
        assert!(large_w > small_w);
    })
    .textures_delta
    .clear();

    ctx.set_zoom_factor(1.5);
    ctx.run_ui(input(0.1, Vec::new()), |ui| {
        zoomed_w = tabular_width(ui.painter(), "12 s", &font_small);
        assert!(ui.ctx().pixels_per_point() > 1.0);
        let (job, _) = tabular_job(ui.painter(), "12 s", &font_small, Color32::WHITE);
        assert_eq!(job.text, "12 s");
    })
    .textures_delta
    .clear();
    assert!(zoomed_w > 0.0);
}

#[test]
fn shimmer_job_coalesces_adjacent_buckets_and_preserves_text() {
    let text = "Esperando primeiro byte do provedor…";
    let job = shimmer_job(text, theme::FS_UI, &theme::DARK, 0.4, 0.75);
    assert_eq!(job.text, text);
    let char_count = text.chars().count();
    assert!(
        job.sections.len() < char_count,
        "shimmer deve agrupar letras vizinhas (teve {} seções para {} chars)",
        job.sections.len(),
        char_count
    );
    assert!(!job.sections.is_empty());
}

#[test]
fn work_live_phase_preserves_network_phases_and_delegates_generic_reply() {
    assert_eq!(
        work_live_phase("Conectando ao provedor").as_deref(),
        Some("Conectando…")
    );
    assert_eq!(
        work_live_phase("Esperando o primeiro byte do provedor").as_deref(),
        Some("Esperando primeiro byte…")
    );
    assert_eq!(
        work_live_phase("Conexão aberta, esperando o conteúdo").as_deref(),
        Some("Conexão aberta…")
    );
    assert_eq!(work_live_phase("O provedor está respondendo"), None);
    assert_eq!(work_live_phase("   "), None);
    assert_eq!(
        work_live_phase("Preparando ferramenta · write · 4,2 KB").as_deref(),
        Some("Escrevendo arquivo · 4,2 KB…")
    );
}

#[test]
fn phase_fade_alpha_ramps_on_change_and_respects_reduced_motion() {
    let ctx = headless();
    let id = Id::unique("teste-fase-fade");
    let mut alpha_start = 0.0;
    let mut alpha_end = 0.0;
    let mut alpha_reduced = 0.0;

    ctx.run_ui(input(1.0, Vec::new()), |ui| {
        alpha_start = phase_fade_alpha(ui.ctx(), id, "Conectando…", false);
    })
    .textures_delta
    .clear();
    assert!((alpha_start - 0.30).abs() < 0.05);

    ctx.run_ui(
        input(1.0 + f64::from(theme::MOTION_FAST) + 0.05, Vec::new()),
        |ui| {
            alpha_end = phase_fade_alpha(ui.ctx(), id, "Conectando…", false);
        },
    )
    .textures_delta
    .clear();
    assert!((alpha_end - 1.0).abs() < 0.001);

    ctx.run_ui(input(2.0, Vec::new()), |ui| {
        alpha_reduced = phase_fade_alpha(ui.ctx(), id, "Pensando…", true);
    })
    .textures_delta
    .clear();
    assert_eq!(alpha_reduced, 1.0);
}

#[test]
fn step_and_group_motion_compute_enter_flash_and_respect_reduced_motion() {
    let (enter0, flash0) = super::steps::step_motion(1000, 1000, 0, true, false);
    assert!(enter0 < 0.01);
    assert_eq!(flash0, 0.0);

    let (enter_done, flash_done) = super::steps::step_motion(2500, 1000, 2400, false, false);
    assert_eq!(enter_done, 1.0);
    assert!(flash_done > 0.7 && flash_done <= 1.0);

    let (enter_red, flash_red) = super::steps::step_motion(2500, 2500, 2500, false, true);
    assert_eq!((enter_red, flash_red), (1.0, 0.0));

    let run = vec![
        Msg::Tool {
            id: "1".into(),
            name: "edit".into(),
            input: "{}".into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 1000,
            ended_ms: 1500,
        },
        Msg::Tool {
            id: "2".into(),
            name: "edit".into(),
            input: "{}".into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 1500,
            ended_ms: 2500,
        },
    ];
    let (g_enter, g_flash) = super::steps::group_motion(&run, 2600, false);
    assert_eq!(g_enter, 1.0);
    assert!(g_flash > 0.7 && g_flash <= 1.0);
    assert_eq!(super::steps::group_motion(&run, 2600, true), (1.0, 0.0));
}

#[test]
fn eased_collapse_skips_body_when_closed_and_renders_when_open() {
    let ctx = headless();
    let id = Id::unique("teste-eased-collapse");
    let mut rendered = 0usize;

    ctx.run_ui(input(0.0, Vec::new()), |ui| {
        ui.data_mut(|d| d.insert_temp(reduce_motion_id(), false));
        eased_collapse(ui, id, false, |_| rendered += 1);
    })
    .textures_delta
    .clear();
    assert_eq!(rendered, 0);

    ctx.run_ui(input(0.05, Vec::new()), |ui| {
        eased_collapse(ui, id, true, |ui| {
            rendered += 1;
            ui.label("corpo");
        });
    })
    .textures_delta
    .clear();
    assert_eq!(rendered, 1);

    // Com "Reduzir animações", recolher volta a pular o corpo no mesmo instante.
    ctx.run_ui(input(0.10, Vec::new()), |ui| {
        ui.data_mut(|d| d.insert_temp(reduce_motion_id(), true));
        eased_collapse(ui, id, false, |_| rendered += 1);
    })
    .textures_delta
    .clear();
    assert_eq!(rendered, 1);
}

#[test]
fn stop_cancels_waiting_prompt_and_holds_queue() {
    let mut app = App::new(Store::default(), None, None);
    let pid = app.store.add_project(
        "p",
        PathBuf::from("/tmp/p"),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let sid = app.store.add_session(pid);
    app.waiting.insert(sid, "mensagem pendente".into());
    assert!(app.busy(sid));
    app.stop(sid);
    assert!(
        !app.waiting.contains_key(&sid),
        "stop deve cancelar mensagem em self.waiting"
    );
    assert!(!app.busy(sid));
    assert!(app.queue_held.contains(&sid), "stop deve segurar a fila");
}

#[test]
fn attach_paths_to_origin_routes_to_origin_draft_after_view_switch() {
    let mut app = App::new(Store::default(), None, None);
    let p1 = app.store.add_project(
        "p1",
        PathBuf::from("/tmp/p1"),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let p2 = app.store.add_project(
        "p2",
        PathBuf::from("/tmp/p2"),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let s1 = app.store.add_session(p1);
    let s2 = app.store.add_session(p2);
    // Usuário abriu o Finder em (s1, p1), mas trocou para (s2, p2) antes de escolher o arquivo.
    app.store.selected_session = Some(s2);
    let focused = app.attach_paths_to_origin(
        Some(s1),
        p1,
        Some(p2),
        vec![PathBuf::from("/tmp/p1/secret.rs")],
    );
    assert!(
        !focused,
        "não deve roubar foco ao anexar no rascunho de outra sessão"
    );
    assert!(
        app.comp.attachments.is_empty(),
        "não deve poluir os anexos da sessão s2 atualmente aberta"
    );
    assert_eq!(
        app.drafts.get(&Some(s1)).map(|(_, a)| a.as_slice()),
        Some(&["secret.rs".to_string()][..]),
        "anexo deve ir para o rascunho da sessão de origem s1"
    );
}

#[test]
fn review_save_editor_on_empty_lines_does_not_panic() {
    let mut rs = super::review::ReviewState::default();
    rs.editor = Some(super::review::ReviewEditor {
        sid: 1,
        scope: "diff".into(),
        file: "a.rs".into(),
        start_idx: 0,
        end_idx: 0,
        draft: "comentário".into(),
        editing_id: None,
        focus: false,
    });
    assert!(!rs.save_editor(&[]));
}

#[test]
fn weighted_tokens_persists_across_restart_and_live_context_reset() {
    use crate::swarm::engine::Host as _;

    let mut app = App::new(Store::default(), None, None);
    let cwd = PathBuf::from("/tmp/slim-weighted-persist-test");
    let pid = app
        .store
        .add_project("p", cwd.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = app.store.add_session(pid);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.swarm = Some(store::SwarmLink::new(
            "sw-1",
            "worker",
            crate::swarm::roster::Role::Worker,
        ));
        s.agent_session = Some("sess-w1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.weighted_tokens = 19_500_000;
    }
    // Sem LIVE_CONTEXT (logo após reiniciar): preserva 19.5M.
    assert_eq!(app.weighted_tokens(sid), 19_500_000);
    // Turno novo no Processo 2 acrescenta 1.000 tokens ponderados em LIVE_CONTEXT.
    crate::slim::record_test_weighted_usage(&cwd, "sess-w1", 1_000);
    assert_eq!(
        app.weighted_tokens(sid),
        19_501_000,
        "primeiro turno pós-reinício deve somar ao acumulado em vez de apagar 19.5M"
    );
    app.sync_weighted_tokens(sid);
    assert_eq!(app.store.session(sid).unwrap().weighted_tokens, 19_501_000);
    assert_eq!(app.weighted_tokens(sid), 19_501_000);
    crate::slim::clear_test_live_context(&cwd, "sess-w1");
}

#[test]
fn resolve_project_drop_handles_downward_upward_and_sorted_orders() {
    let mut st = Store::default();
    let p0 = st.add_project(
        "Zebra",
        PathBuf::from("/z"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let p1 = st.add_project(
        "Alpha",
        PathBuf::from("/a"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let p2 = st.add_project("Beta", PathBuf::from("/b"), AgentKind::Slim, Autonomy::Edit);
    // Ordem visual alfabética: [Alpha (1), Beta (2), Zebra (0)].
    let alpha_order = [1, 2, 0];

    // Sem mover: soltar no próprio vão antes de Beta não altera.
    assert_eq!(
        super::sidebar::resolve_project_drop(&st.projects, &alpha_order, p1, p2, false),
        Some((0, 0))
    );
    // Arrastar para baixo (Alpha antes de Zebra) compensa a remoção de Alpha.
    assert_eq!(
        super::sidebar::resolve_project_drop(&st.projects, &alpha_order, p1, p0, false),
        Some((0, 1))
    );
    // Arrastar para baixo (Alpha depois de Zebra) vai para o fim (índice 2).
    assert_eq!(
        super::sidebar::resolve_project_drop(&st.projects, &alpha_order, p1, p0, true),
        Some((0, 2))
    );
    // Arrastar último projeto (Zebra) depois de si mesmo continua no fim (2 -> 2).
    assert_eq!(
        super::sidebar::resolve_project_drop(&st.projects, &alpha_order, p0, p0, true),
        Some((2, 2))
    );
    // Arrastar para cima (Zebra antes de Beta) vai para índice 1.
    assert_eq!(
        super::sidebar::resolve_project_drop(&st.projects, &alpha_order, p0, p2, false),
        Some((2, 1))
    );
}

#[test]
fn sidebar_project_drag_and_drop_places_downward_and_sorted_projects_accurately() {
    let ctx = headless();
    ctx.enable_accesskit();

    let project_center = |out: &egui::FullOutput, name: &str| -> egui::Pos2 {
        let b = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name) && n.role() == egui::accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("linha do projeto {name}"));
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };

    let drag =
        |ctx: &egui::Context, app: &mut App, t: &mut f64, from: egui::Pos2, to: egui::Pos2| {
            let mut step = |events: Vec<egui::Event>| {
                *t += 0.05;
                let mut full = ctx.run_ui(input(*t, events), |ui| {
                    ui.set_max_width(280.0);
                    app.sidebar_lists(ui, None);
                });
                full.textures_delta.clear();
                full
            };
            step(vec![
                egui::Event::PointerMoved(from),
                egui::Event::PointerButton {
                    pos: from,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            // Passos intermediários garantem que o egui ultrapasse o limiar de drag_started().
            let mid = egui::pos2(from.x, (from.y + to.y) * 0.5);
            step(vec![egui::Event::PointerMoved(mid)]);
            step(vec![egui::Event::PointerMoved(to)]);
            step(vec![
                egui::Event::PointerMoved(to),
                egui::Event::PointerButton {
                    pos: to,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        };

    let render_sidebar = |ctx: &egui::Context, app: &mut App, t: &mut f64| {
        *t += 0.05;
        let mut full = ctx.run_ui(input(*t, Vec::new()), |ui| {
            ui.set_max_width(280.0);
            app.sidebar_lists(ui, None);
        });
        full.textures_delta.clear();
        full
    };

    // 1) SortOrder::Manual: arrastar P0 para baixo em todos os vãos e P2 para cima.
    let mut app = App::new(Store::default(), None, None);
    let p0 = app
        .store
        .add_project("P0", PathBuf::from("/p0"), AgentKind::Slim, Autonomy::Edit);
    let p1 = app
        .store
        .add_project("P1", PathBuf::from("/p1"), AgentKind::Slim, Autonomy::Edit);
    let p2 = app
        .store
        .add_project("P2", PathBuf::from("/p2"), AgentKind::Slim, Autonomy::Edit);
    app.store.settings.sort = store::SortOrder::Manual;
    let mut t = 0.0;

    let out = render_sidebar(&ctx, &mut app, &mut t);
    let c0 = project_center(&out, "P0");
    let c1 = project_center(&out, "P1");

    // P0 logo acima do centro de P1 (entre P0.center e P1.center -> antes de P1): fica [P0, P1, P2].
    drag(&ctx, &mut app, &mut t, c0, egui::pos2(c0.x, c1.y - 3.0));
    assert_eq!(
        app.store.projects.iter().map(|p| p.id).collect::<Vec<_>>(),
        [p0, p1, p2]
    );

    // P0 entre P1.center e P2.center (antes de P2): vira [P1, P0, P2].
    let out = render_sidebar(&ctx, &mut app, &mut t);
    let c0 = project_center(&out, "P0");
    let c2 = project_center(&out, "P2");
    drag(&ctx, &mut app, &mut t, c0, egui::pos2(c0.x, c2.y - 3.0));
    assert_eq!(
        app.store.projects.iter().map(|p| p.id).collect::<Vec<_>>(),
        [p1, p0, p2]
    );

    // P1 para depois de P2 (abaixo de P2.center): vira [P0, P2, P1].
    let out = render_sidebar(&ctx, &mut app, &mut t);
    let c1 = project_center(&out, "P1");
    let c2 = project_center(&out, "P2");
    drag(&ctx, &mut app, &mut t, c1, egui::pos2(c1.x, c2.y + 4.0));
    assert_eq!(
        app.store.projects.iter().map(|p| p.id).collect::<Vec<_>>(),
        [p0, p2, p1]
    );

    // P1 para cima antes de P2: volta para [P0, P1, P2].
    let out = render_sidebar(&ctx, &mut app, &mut t);
    let c1 = project_center(&out, "P1");
    let c2 = project_center(&out, "P2");
    drag(&ctx, &mut app, &mut t, c1, egui::pos2(c1.x, c2.y - 3.0));
    assert_eq!(
        app.store.projects.iter().map(|p| p.id).collect::<Vec<_>>(),
        [p0, p1, p2]
    );

    // 2) SortOrder::Alphabetical: preserva a ordem visual dos outros projetos ao virar Manual.
    let mut app_alpha = App::new(Store::default(), None, None);
    let zebra = app_alpha.store.add_project(
        "Zebra",
        PathBuf::from("/z"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let alpha = app_alpha.store.add_project(
        "Alpha",
        PathBuf::from("/a"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let beta =
        app_alpha
            .store
            .add_project("Beta", PathBuf::from("/b"), AgentKind::Slim, Autonomy::Edit);
    app_alpha.store.settings.sort = store::SortOrder::Alphabetical;

    let out = render_sidebar(&ctx, &mut app_alpha, &mut t);
    // Visual: [Alpha, Beta, Zebra]. Arrastar Zebra antes de Beta -> [Alpha, Zebra, Beta].
    let cz = project_center(&out, "Zebra");
    let cb = project_center(&out, "Beta");
    drag(
        &ctx,
        &mut app_alpha,
        &mut t,
        cz,
        egui::pos2(cz.x, cb.y - 3.0),
    );
    assert_eq!(app_alpha.store.settings.sort, store::SortOrder::Manual);
    assert_eq!(
        app_alpha
            .store
            .projects
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [alpha, zebra, beta]
    );

    // 3) SortOrder::Recent: aplica a ordem visual recente antes de mover.
    let mut app_rec = App::new(Store::default(), None, None);
    let old = app_rec.store.add_project(
        "Old",
        PathBuf::from("/old"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let mid = app_rec.store.add_project(
        "Mid",
        PathBuf::from("/mid"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let new = app_rec.store.add_project(
        "New",
        PathBuf::from("/new"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    app_rec.store.projects[0].created_ms = 100;
    app_rec.store.projects[1].created_ms = 200;
    app_rec.store.projects[2].created_ms = 300;
    app_rec.store.settings.sort = store::SortOrder::Recent;

    let out = render_sidebar(&ctx, &mut app_rec, &mut t);
    // Visual Recent: [New, Mid, Old]. Arrastar New para depois de Mid (antes de Old) -> [Mid, New, Old].
    let cn = project_center(&out, "New");
    let co = project_center(&out, "Old");
    drag(&ctx, &mut app_rec, &mut t, cn, egui::pos2(cn.x, co.y - 3.0));
    assert_eq!(app_rec.store.settings.sort, store::SortOrder::Manual);
    assert_eq!(
        app_rec
            .store
            .projects
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [mid, new, old]
    );
}

#[test]
fn deleting_last_custom_wallpaper_while_filtered_resets_to_all() {
    use crate::backdrop::{BackdropState, catalog::BackdropCategory};

    let ctx = headless();
    ctx.enable_accesskit();

    let dir = crate::util::TestDir::new("backdrop-custom-del");
    let img_path = dir.path().join("custom.png");
    crate::save_png(
        &img_path,
        &egui::ColorImage::filled([2, 2], egui::Color32::BLUE),
    )
    .expect("save png");
    std::fs::write(
        dir.path().join("index.json"),
        r#"{"items":[{"id":"user:custom-1","name":"MeuFundo","file":"custom.png"}]}"#,
    )
    .expect("write index.json");

    let mut app = App::new(Store::default(), None, None);
    app.backdrop = BackdropState::new(dir.path().to_path_buf(), None);
    app.backdrop.filter = Some(BackdropCategory::Custom);
    assert_eq!(app.backdrop.user_wallpapers().len(), 1);

    let out = run_frame(&ctx, 0.0, |ui| {
        ui.set_max_width(520.0);
        app.settings_backdrop_card(ui);
    });
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let tile_bounds = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("MeuFundo") && n.role() == egui::accesskit::Role::Button)
        .and_then(|(_, n)| n.bounds())
        .expect("tile do fundo customizado");
    // O botão "✕" fica no canto superior direito da miniatura (right - 24..right - 6, top + 6..top + 24).
    let x_pos = egui::pos2(
        (tile_bounds.x1 - 15.0) as f32,
        (tile_bounds.y0 + 15.0) as f32,
    );
    click_at(&ctx, x_pos, 0.1, |ui| {
        ui.set_max_width(520.0);
        app.settings_backdrop_card(ui);
    });

    assert!(app.backdrop.user_wallpapers().is_empty());
    assert_eq!(app.backdrop.filter, None);

    let out = run_frame(&ctx, 0.2, |ui| {
        ui.set_max_width(520.0);
        app.settings_backdrop_card(ui);
    });
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let first_builtin = crate::backdrop::catalog::BUILTINS[0].name;
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some(first_builtin)
                && n.role() == egui::accesskit::Role::Button),
        "fundos embutidos devem reaparecer imediatamente após remover o último personalizado"
    );
}

#[test]
fn sidebar_project_menu_move_respects_visual_sort_order() {
    let ctx = headless();
    ctx.enable_accesskit();

    let btn_pos = |out: &egui::FullOutput, label: &str| {
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label() == Some(label)
                    && matches!(
                        n.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                    )
            })
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("botão do menu {label:?} não encontrado"));
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };

    // Caso 1: Alphabetical ["A", "B", "C"] a partir de ["C", "A", "B"], mover "B" para cima -> ["B", "A", "C"].
    let mut app = App::new(Store::default(), None, None);
    app.store
        .add_project("C", PathBuf::from("/c"), AgentKind::Slim, Autonomy::Edit);
    app.store
        .add_project("A", PathBuf::from("/a"), AgentKind::Slim, Autonomy::Edit);
    let b_id = app
        .store
        .add_project("B", PathBuf::from("/b"), AgentKind::Slim, Autonomy::Edit);
    app.store.settings.sort = store::SortOrder::Alphabetical;

    let proj_b = app.store.project(b_id).unwrap().clone();
    let out = run_frame(&ctx, 0.0, |ui| app.project_menu(ui, &proj_b));
    let up_pos = btn_pos(&out, "Mover para cima");
    click_at(&ctx, up_pos, 0.1, |ui| app.project_menu(ui, &proj_b));

    assert_eq!(app.store.settings.sort, store::SortOrder::Manual);
    let names: Vec<&str> = app.store.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["B", "A", "C"]);

    // Caso 2: Alphabetical ["A", "B", "C"] a partir de ["C", "A", "B"], mover "C" para cima -> ["A", "C", "B"].
    let mut app2 = App::new(Store::default(), None, None);
    let c_id = app2
        .store
        .add_project("C", PathBuf::from("/c"), AgentKind::Slim, Autonomy::Edit);
    app2.store
        .add_project("A", PathBuf::from("/a"), AgentKind::Slim, Autonomy::Edit);
    app2.store
        .add_project("B", PathBuf::from("/b"), AgentKind::Slim, Autonomy::Edit);
    app2.store.settings.sort = store::SortOrder::Alphabetical;

    let proj_c = app2.store.project(c_id).unwrap().clone();
    let out = run_frame(&ctx, 0.2, |ui| app2.project_menu(ui, &proj_c));
    let up_pos = btn_pos(&out, "Mover para cima");
    click_at(&ctx, up_pos, 0.3, |ui| app2.project_menu(ui, &proj_c));

    assert_eq!(app2.store.settings.sort, store::SortOrder::Manual);
    let names2: Vec<&str> = app2
        .store
        .projects
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names2, ["A", "C", "B"]);
}

#[test]
fn edit_project_updates_and_clears_provider_with_model() {
    use slim_tui::api::LoginProvider;

    let ctx = headless();
    ctx.enable_accesskit();

    let dir = crate::util::TestDir::new("edit-proj-provider");
    let mut app = App::new(Store::default(), None, None);
    app.accounts.connected[crate::accounts::index(LoginProvider::Anthropic)] = true;
    app.accounts.connected[crate::accounts::index(LoginProvider::OpenAiCodex)] = true;
    app.accounts.active = Some(LoginProvider::OpenAiCodex);

    let pid = app.store.add_project(
        "P",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = app.store.add_session(pid);
    if let Some(pr) = app.store.project_mut(pid) {
        pr.provider = "anthropic".into();
        pr.model = "claude-sonnet-4-5".into();
    }

    let codex_model = app
        .accounts
        .catalog(LoginProvider::OpenAiCodex)
        .expect("catálogo codex")
        .models[0]
        .clone();
    let codex_row_label = if codex_model.name.is_empty() {
        codex_model.id.as_str()
    } else {
        codex_model.name.as_str()
    };

    let find_btn = |out: &egui::FullOutput, prefix: &str| {
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                matches!(
                    n.role(),
                    egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                ) && n.label().is_some_and(|l| l.starts_with(prefix))
            })
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("botão esperado {prefix:?} não encontrado"));
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };

    // 1) Abre Editar projeto, escolhe um modelo do Codex em "Escolher" e salva.
    let proj = app.store.project(pid).unwrap().clone();
    app.edit_project(&proj);
    let _ = run_frame(&ctx, 0.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.4, |ui| app.dialogs(ui.ctx()));
    let choose_pos = find_btn(&out, "Escolher");
    click_at(&ctx, choose_pos, 0.5, |ui| app.dialogs(ui.ctx()));

    let out = run_frame(&ctx, 0.6, |ui| app.dialogs(ui.ctx()));
    let model_pos = find_btn(&out, codex_row_label);
    click_at(&ctx, model_pos, 0.7, |ui| app.dialogs(ui.ctx()));

    let out = run_frame(&ctx, 0.8, |ui| app.dialogs(ui.ctx()));
    let save_pos = find_btn(&out, "Salvar");
    click_at(&ctx, save_pos, 0.9, |ui| app.dialogs(ui.ctx()));

    let pr = app.store.project(pid).unwrap();
    assert_eq!(pr.model, codex_model.id);
    assert_eq!(pr.provider, "openai-codex");
    let req = app.run_request(sid, "oi".into()).expect("run_request");
    assert_eq!(req.provider, "openai-codex");
    assert_eq!(app.accounts.active, Some(LoginProvider::OpenAiCodex));

    // Deixa a animação de saída do diálogo encerrar antes de reabrir o mesmo diálogo.
    let _ = run_frame(&ctx, 1.3, |ui| app.dialogs(ui.ctx()));

    // 2) Reabre Editar projeto, escolhe "Modelo padrão" e salva: limpa model e provider.
    let proj = app.store.project(pid).unwrap().clone();
    app.edit_project(&proj);
    let _ = run_frame(&ctx, 1.4, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 1.7, |ui| app.dialogs(ui.ctx()));
    let choose_pos = find_btn(&out, "Escolher");
    click_at(&ctx, choose_pos, 1.8, |ui| app.dialogs(ui.ctx()));

    let out = run_frame(&ctx, 1.9, |ui| app.dialogs(ui.ctx()));
    let default_pos = find_btn(&out, "Modelo padrão");
    click_at(&ctx, default_pos, 2.0, |ui| app.dialogs(ui.ctx()));

    let out = run_frame(&ctx, 2.1, |ui| app.dialogs(ui.ctx()));
    let save_pos = find_btn(&out, "Salvar");
    click_at(&ctx, save_pos, 2.2, |ui| app.dialogs(ui.ctx()));

    let pr = app.store.project(pid).unwrap();
    assert!(pr.model.is_empty());
    assert!(pr.provider.is_empty());
}

#[test]
fn composer_one_line_chips_do_not_overlap_text_edit() {
    use slim_tui::api::LoginProvider;

    let ctx = headless();
    ctx.enable_accesskit();

    let mut app = App::new(Store::default(), None, None);
    app.accounts.connected[crate::accounts::index(LoginProvider::OpenAiCodex)] = true;
    app.accounts.active = Some(LoginProvider::OpenAiCodex);
    app.accounts.catalogs[crate::accounts::index(LoginProvider::OpenAiCodex)] =
        Some(crate::accounts::Catalog {
            models: vec![crate::accounts::Model {
                id: "model-with-a-very-long-display-name-35ch".into(),
                name: "Model With A Very Long Name 35Chars".into(),
                context_tokens: 200_000,
                efforts: vec!["low", "medium", "high", "xhigh"],
            }],
            source: crate::accounts::Source::Live,
        });
    let pid = app
        .store
        .add_project("P", std::env::temp_dir(), AgentKind::Slim, Autonomy::Full);
    if let Some(pr) = app.store.project_mut(pid) {
        pr.provider = "openai-codex".into();
        pr.model = "model-with-a-very-long-display-name-35ch".into();
        pr.effort = "high".into();
    }
    let sid = app.store.add_session(pid);
    app.store.selected_session = Some(sid);
    app.comp.skills_index = Some((
        std::env::temp_dir(),
        Instant::now(),
        std::sync::Arc::new(Vec::new()),
    ));
    app.composer = "x".repeat(20);

    for (t, width, expect_one_line) in
        [(0.0, 540.0, false), (0.2, 600.0, false), (0.4, 860.0, true)]
    {
        let out = run_frame(&ctx, t, |ui| {
            ui.set_max_width(width);
            app.composer_box(ui, Some(sid));
        });
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let edit_bounds = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::MultilineTextInput)
            .and_then(|(_, n)| n.bounds())
            .expect("TextEdit do composer");
        let mode_bounds = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label().is_some_and(|l| l.starts_with("Acesso total"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("chip de modo");

        let stacked = mode_bounds.y0 >= edit_bounds.y1 - 1.0;
        let side_by_side = edit_bounds.x1 <= mode_bounds.x0 + 0.5;
        assert!(
            stacked || side_by_side,
            "largura {width}: chips sobrepõem o TextEdit (edit={edit_bounds:?}, mode={mode_bounds:?})"
        );
        assert_eq!(
            !stacked, expect_one_line,
            "largura {width}: layout inesperado (edit={edit_bounds:?}, mode={mode_bounds:?})"
        );
    }
}

#[test]
fn swarm_sleep_gap_does_not_emit_false_silent_alert_before_tick_watch() {
    use crate::swarm::engine::{Host, SILENT_S, State};
    use crate::swarm::roster::{MemberSpec, Role, Workspace};

    let (mut app, coord_sid, dir) = mock_app("swarm-sleep-gap");
    app.swarm.root = dir.join("swarms");
    assert!(
        app.swarm_on_send(coord_sid, "/swarm test sleep gap")
            .is_some()
    );
    let swarm_id = app
        .store
        .session(coord_sid)
        .unwrap()
        .swarm
        .clone()
        .unwrap()
        .id;
    let worker_spec = MemberSpec {
        name: "worker".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: crate::swarm::mentions::COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Mock,
        workspace: Workspace::Same,
        readonly: false,
        with: String::new(),
        channels: Vec::new(),
    };
    let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();
    let (h, _tx) = crate::slim::scripted_run();
    app.runs.insert(worker_sid, h);
    let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
    let board = crate::swarm::board::Board::at(&eng.dir);
    board
        .append(crate::swarm::board::Entry::control(
            crate::swarm::roster::APP,
            crate::swarm::roster::Control::Add {
                member: MemberSpec {
                    session_id: worker_sid,
                    ..worker_spec
                },
            },
        ))
        .unwrap();
    eng.poll(&mut app).unwrap();
    app.swarm.engines.insert(swarm_id.clone(), eng);

    let long_ago = app.now_s() - SILENT_S - 5.0;

    // 1. Chamada direta de `app.pump()` sem `tick_watch` prévio não acusa falso travamento.
    app.watch
        .insert(worker_sid, crate::watchdog::Watch::new(long_ago));
    app.swarm.polled = None;
    app.pump();
    {
        let eng = &app.swarm.engines[&swarm_id];
        assert_eq!(eng.state("worker", &app), State::Working);
        assert!(
            !eng.entries.iter().any(|e| e.text.contains("looks stuck")),
            "pump() após salto de relógio não deve emitir nota de travamento"
        );
    }

    // 2. Ciclo completo de `App::background`: `tick_watch` compensa antes de `swarm_pump`.
    app.watch
        .insert(worker_sid, crate::watchdog::Watch::new(long_ago));
    app.swarm.polled = None;
    let ctx = headless();
    let _ = hidden_tick(&ctx, &mut app, false);
    {
        let eng = &app.swarm.engines[&swarm_id];
        assert_eq!(eng.state("worker", &app), State::Working);
        assert!(
            !eng.entries.iter().any(|e| e.text.contains("looks stuck")),
            "background() após salto de relógio não deve emitir nota de travamento"
        );
    }
    assert!(app.watch[&worker_sid].stall(app.now_s()) < 1.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn default_provider_project_ensures_accounts_status_across_startup_run_assist_and_edit_dialog() {
    use slim_tui::api::LoginProvider;

    let ctx = headless();
    ctx.enable_accesskit();

    let dir = crate::util::TestDir::new("default-provider-ensure-status");
    let mut st = Store::default();
    let pid = st.add_project(
        "P",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);

    assert!(
        app.accounts.is_status_loaded(),
        "App::new deve carregar status_loaded na inicialização"
    );

    app.accounts.connected[crate::accounts::index(LoginProvider::OpenAiCodex)] = true;
    app.accounts.active = Some(LoginProvider::OpenAiCodex);

    let proj = app.store.project(pid).unwrap().clone();
    assert!(proj.provider.is_empty());

    // 1) prewarm_request e run_request com projeto usando provedor padrão (`provider == ""`).
    app.accounts.offline = false;
    let pre = app.prewarm_request(sid).expect("prewarm_request");
    assert_eq!(pre.provider, "openai-codex");
    app.accounts.offline = true;

    app.accounts.reset_status_loaded_for_test();
    assert!(!app.accounts.is_status_loaded());
    let req = app.run_request(sid, "oi".into()).expect("run_request");
    assert!(app.accounts.is_status_loaded());
    assert_eq!(req.provider, "openai-codex");

    // 2) assist (títulos/commit/revisão) com projeto usando provedor padrão.
    app.accounts.reset_status_loaded_for_test();
    assert_eq!(
        app.resolve_assist_provider(Some(pid)),
        Some(LoginProvider::OpenAiCodex)
    );
    assert!(app.accounts.is_status_loaded());

    app.accounts.reset_status_loaded_for_test();
    let target = app.resolve_turn_review_target(&proj, "");
    assert!(app.accounts.is_status_loaded());
    assert_eq!(target.map(|(p, _)| p), Some(LoginProvider::OpenAiCodex));

    // 3) edit_project e renderização do Dialog::EditProject.
    app.accounts.reset_status_loaded_for_test();
    app.edit_project(&proj);
    assert!(app.accounts.is_status_loaded());

    app.accounts.reset_status_loaded_for_test();
    let _ = run_frame(&ctx, 0.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.4, |ui| app.dialogs(ui.ctx()));
    assert!(app.accounts.is_status_loaded());
    let update = out.platform_output.accesskit_update.expect("accesskit");
    assert!(
        update.nodes.iter().any(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_some_and(|l| l.starts_with("Escolher"))
        }),
        "Dialog::EditProject deve exibir o seletor de modelos para projeto com provedor padrão"
    );
}

#[cfg(unix)]
#[test]
fn symlinked_workspace_tree_entries_match_git_changes_and_relative_paths() {
    let ctx = headless();
    ctx.enable_accesskit();

    let base = crate::util::TestDir::new("symlink-ws-tree");
    let target = base.path().join("target");
    let link = base.path().join("link");
    std::fs::create_dir_all(target.join("src")).unwrap();
    std::fs::write(target.join("README.md"), "clean\n").unwrap();
    std::fs::write(target.join("src/main.rs"), "fn main() {}\n").unwrap();

    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&target)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out);
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Teste"]);
    git(&["config", "user.email", "t@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
    std::fs::write(
        target.join("src/main.rs"),
        "fn main() { println!(\"edit\"); }\n",
    )
    .unwrap();

    std::os::unix::fs::symlink(&target, &link).unwrap();

    let mut st = Store::default();
    let pid = st.add_project("Symlinked", link.clone(), AgentKind::Slim, Autonomy::Edit);
    let _sid = st.add_session(pid);
    let mut app = App::new(st, None, None);

    let daemon = slim_core::project_index::for_workspace(&link).unwrap();
    app.ws.index.daemon = Some(daemon);

    let changes = workspace::git_status(&link).unwrap();
    let (changed, changed_dirs) = ws::changed_paths(&link, &changes);
    app.ws.changes.changed = changed;
    app.ws.changes.changed_dirs = changed_dirs;
    app.ws.tree.modified_only = true;
    app.ws.tree.open_dirs.insert(link.join("src"));

    let proj = app.store.project(pid).unwrap().clone();
    let out = run_frame(&ctx, 0.0, |ui| {
        app.files_tab(ui, &proj);
    });

    let root_entries = &app.ws.tree.dir_cache[&link].0;
    let src_entry = root_entries
        .iter()
        .find(|e| e.name == "src")
        .expect("src na raiz");
    assert_eq!(src_entry.path, link.join("src"));
    assert!(
        app.ws.changes.changed_dirs.contains(&src_entry.path),
        "pasta src deve bater com changed_dirs"
    );

    let src_entries = &app.ws.tree.dir_cache[&link.join("src")].0;
    let main_entry = src_entries
        .iter()
        .find(|e| e.name == "main.rs")
        .expect("main.rs em src");
    assert_eq!(main_entry.path, link.join("src/main.rs"));
    assert!(
        app.ws.changes.changed.contains_key(&main_entry.path),
        "main.rs deve bater com changed"
    );
    assert_eq!(
        rel_to_workspace(&main_entry.path, &link, &proj.path),
        "src/main.rs"
    );

    let update = out.platform_output.accesskit_update.expect("accesskit");
    let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(
        labels.iter().any(|l| l.contains("src")),
        "src deve aparecer no filtro M: {labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.contains("main.rs")),
        "main.rs deve aparecer no filtro M: {labels:?}"
    );
    assert!(
        !labels.iter().any(|l| l.contains("README.md")),
        "README.md limpo deve ficar oculto no filtro M: {labels:?}"
    );
}

#[test]
fn waiting_prompt_persisted_separately_does_not_duplicate_user_msg_or_expose_wrapped_prompt_on_restart()
 {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, sid, dir) = mock_app("waiting-restart");
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app.send(sid, "/subagents check modules".into());

    assert!(app.waiting.contains_key(&sid));
    assert!(app.waiting[&sid].contains("[Diretiva /subagents]"));
    assert_eq!(app.store.session(sid).unwrap().messages.len(), 1);

    app.sync_saved_queues();
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }

    let json = serde_json::to_string(&app.store).unwrap();
    let saved: Store = serde_json::from_str(&json).unwrap();
    let mut reopened = App::new(saved.clone(), None, None);

    assert!(
        reopened
            .waiting_held
            .get(&sid)
            .is_some_and(|w| w.contains("[Diretiva /subagents]"))
    );
    assert!(!reopened.queued.contains_key(&sid));
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));

    // A bandeja mostra o chip pausado sem expor o prompt expandido nem oferecer Editar.
    let chip = reopened.queue_chip(sid).expect("chip da fila pausada");
    assert!(chip.text.contains("Na fila · pausada"), "{}", chip.text);
    assert!(
        chip.text.contains("/subagents check modules"),
        "{}",
        chip.text
    );
    assert!(
        !chip.text.contains("[Diretiva /subagents]"),
        "não deve expor diretiva expandida: {}",
        chip.text
    );

    let out = run_frame(&ctx, 0.0, |ui| {
        reopened.work_strip(ui, sid);
    });
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let btn_labels: Vec<&str> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
        .filter_map(|(_, n)| n.label())
        .collect();
    assert!(
        btn_labels.iter().any(|l| l.starts_with("Enviar")),
        "{btn_labels:?}"
    );
    assert!(
        btn_labels.iter().any(|l| l.starts_with("Cancelar")),
        "{btn_labels:?}"
    );
    assert!(
        !btn_labels.iter().any(|l| l.starts_with("Editar")),
        "{btn_labels:?}"
    );

    // Ao clicar em Enviar (soltar `queue_held`), `send_queued` usa `start_run` uma única vez.
    reopened.queue_held.remove(&sid);
    reopened.send_queued();
    let t0 = Instant::now();
    while (reopened.busy(sid) || !reopened.closing.is_empty())
        && t0.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }

    let msgs = &reopened.store.session(sid).unwrap().messages;
    let user_msgs: Vec<&str> = msgs
        .iter()
        .filter_map(|m| match m {
            Msg::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        user_msgs,
        ["/subagents check modules"],
        "não deve duplicar Msg::User nem gravar prompt expandido: {msgs:?}"
    );
    let replies: Vec<&str> = msgs
        .iter()
        .filter_map(|m| match m {
            Msg::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let recebi_count = replies.iter().filter(|r| r.contains("Recebi:")).count();
    assert_eq!(
        recebi_count, 1,
        "deve executar exatamente um turno: {replies:?}"
    );
    assert!(
        replies.contains(&"Recebi: check modules"),
        "o turno deve receber o prompt expandido uma vez: {replies:?}"
    );
    let done = msgs
        .iter()
        .filter(|m| matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído")))
        .count();
    assert_eq!(done, 1, "deve concluir exatamente um turno: {msgs:?}");

    // Arquivo antigo sem campo `waiting` desserializa normalmente.
    let legacy_json = json.replace("\"waiting\":", "\"legacy_ignored\":");
    let legacy: Store = serde_json::from_str(&legacy_json).unwrap();
    assert!(legacy.session(sid).unwrap().waiting.is_none());

    // Cancelar na fila pausada descarta `waiting_held` sem preencher o composer.
    let mut cancelled = App::new(saved, None, None);
    let cancel_pos = {
        let out = run_frame(&ctx, 0.2, |ui| {
            cancelled.work_strip(ui, sid);
        });
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label().is_some_and(|l| l.starts_with("Cancelar"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("botão Cancelar");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, cancel_pos, 0.3, |ui| {
        cancelled.work_strip(ui, sid);
    });
    assert!(!cancelled.waiting_held.contains_key(&sid));
    assert!(!cancelled.queue_held.contains(&sid));
    assert!(cancelled.composer.is_empty());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn backdrop_preview_scrim_softens_in_settings_backdrop_tab() {
    fn scrim_alpha(out: &egui::FullOutput, rect: egui::Rect) -> Option<u8> {
        fn find(shape: &egui::Shape, rect: egui::Rect) -> Option<u8> {
            match shape {
                egui::Shape::Rect(r)
                    if r.rect == rect
                        && r.fill.r() == 0
                        && r.fill.g() == 0
                        && r.fill.b() == 0
                        && r.fill.a() > 0 =>
                {
                    Some(r.fill.a())
                }
                egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| find(s, rect)),
                _ => None,
            }
        }
        out.shapes.iter().rev().find_map(|cs| find(&cs.shape, rect))
    }

    let mut st = Store::default();
    st.settings.theme = ThemePref::Dark;
    let mut app = App::new(st, None, None);
    let ctx = headless();

    app.open_settings();
    app.dlg.settings_tab = SettingsTab::General;
    let _ = run_frame(&ctx, 0.0, |ui| app.frame(ui));
    let out_general = run_frame(&ctx, 0.5, |ui| app.frame(ui));
    let rect = ctx.content_rect();
    assert_eq!(
        scrim_alpha(&out_general, rect),
        Some(160),
        "fora da aba Fundo, o véu escuro fica em 160"
    );

    app.dlg.settings_tab = SettingsTab::Backdrop;
    let _ = run_frame(&ctx, 0.55, |ui| app.frame(ui));
    let out_backdrop = run_frame(&ctx, 0.55 + theme::MOTION_MOVE as f64 + 0.2, |ui| {
        app.frame(ui)
    });
    let alpha_backdrop = scrim_alpha(&out_backdrop, rect).expect("scrim na aba Fundo");
    assert!(
        alpha_backdrop < 160 && (alpha_backdrop as i16 - 92).abs() <= 2,
        "na aba Fundo, o véu deve suavizar para ~92; veio {alpha_backdrop}"
    );
    assert!(app.backdrop.preview_active);

    app.dlg.settings_tab = SettingsTab::General;
    let _ = run_frame(&ctx, 1.3, |ui| app.frame(ui));
    let out_restored = run_frame(&ctx, 1.3 + theme::MOTION_MOVE as f64 + 0.2, |ui| {
        app.frame(ui)
    });
    assert_eq!(
        scrim_alpha(&out_restored, rect),
        Some(160),
        "ao voltar para Geral, o véu volta a 160"
    );
    assert!(!app.backdrop.preview_active);
}

#[test]
fn picking_default_model_row_in_model_chip_preserves_effort_and_updates_context_window() {
    use slim_tui::api::LoginProvider as L;

    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        PathBuf::from("/tmp/proj"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    if let Some(pr) = st.project_mut(pid) {
        pr.provider = crate::accounts::meta(L::Anthropic).store_key.to_string();
        pr.model = "claude-opus-4-5".into();
        pr.effort = "low".into();
    }
    if let Some(s) = st.session_mut(sid) {
        s.context = (50_000, 200_000);
    }

    let mut app = App::new(st, None, None);
    app.accounts = crate::accounts::Accounts::demo("");
    app.accounts.active = Some(L::Anthropic);
    app.accounts.default_model = Some("claude-sonnet-4-6".into());
    app.accounts.catalogs[crate::accounts::index(L::Anthropic)] = Some(crate::accounts::Catalog {
        models: vec![
            crate::accounts::Model {
                id: "claude-sonnet-4-6".into(),
                name: "Claude Sonnet 4.6".into(),
                context_tokens: 1_000_000,
                efforts: vec!["low", "medium", "high", "max"],
            },
            crate::accounts::Model {
                id: "claude-opus-4-5".into(),
                name: "Claude Opus 4.5".into(),
                context_tokens: 200_000,
                efforts: vec!["low", "medium", "high"],
            },
        ],
        source: crate::accounts::Source::Live,
    });

    let ctx = headless();
    ctx.enable_accesskit();
    let _ = run_frame(&ctx, 0.0, |ui| app.model_chip(ui, pid));
    let chip_pos = {
        let out = run_frame(&ctx, 0.05, |ui| app.model_chip(ui, pid));
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
            .expect("chip do modelo");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, chip_pos, 0.1, |ui| app.model_chip(ui, pid));

    let default_row_pos = {
        let out = run_frame(&ctx, 0.15, |ui| app.model_chip(ui, pid));
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                matches!(
                    n.role(),
                    egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                ) && n
                    .label()
                    .is_some_and(|l| l.starts_with("Claude Sonnet 4.6"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("linha do modelo padrão");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, default_row_pos, 0.2, |ui| app.model_chip(ui, pid));

    let pr = app.store.project(pid).unwrap();
    assert_eq!(pr.model, "", "escolher a linha padrão grava modelo vazio");
    assert_eq!(
        pr.effort, "low",
        "o esforço válido no default_model deve ser preservado"
    );
    assert_eq!(
        app.store.session(sid).unwrap().context.1,
        1_000_000,
        "a janela de contexto deve atualizar para a do default_model"
    );
}

#[test]
fn submit_composer_and_review_keep_waiting_held_paused_until_resolved() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, sid, dir) = mock_app("waiting-held-submit");
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app.send(sid, "primeira".into());
    assert_eq!(app.waiting.get(&sid).map(String::as_str), Some("primeira"));

    app.sync_saved_queues();
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }

    let saved: Store = serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
    let mut reopened = App::new(saved, None, None);
    reopened.store.selected_session = Some(sid);
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));

    // Submeter no composer com `waiting_held` ativo deve bloquear sem limpar o rascunho nem soltar `queue_held`.
    reopened.composer = "segunda".into();
    reopened.submit_composer();
    reopened.pump();
    reopened.send_queued();

    assert_eq!(reopened.composer, "segunda");
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));
    assert!(
        reopened
            .toasts
            .iter()
            .any(|t| t.msg.contains("fila pausada"))
    );

    // Enviar revisão com `waiting_held` ativo também deve preservar os comentários e a fila pausada.
    let diff_lines = vec![steps::diff_line(workspace::DiffKind::Add, "let x = 1;")];
    let rctx = review::DiffReviewCtx {
        sid,
        scope: review::CHANGES_STAGED,
        file: "src/lib.rs",
        lines: &diff_lines,
    };
    reopened.review.click_line(&rctx, 0, false);
    reopened.review.editor.as_mut().unwrap().draft = "ajustar".into();
    assert!(reopened.review.save_editor(&diff_lines));
    let send_review_pos = {
        let out = run_frame(&ctx, 0.0, |ui| {
            reopened.review_strip(ui, sid);
        });
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label().is_some_and(|l| l.starts_with("Enviar revisão"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("botão Enviar revisão");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, send_review_pos, 0.05, |ui| {
        reopened.review_strip(ui, sid);
    });
    reopened.pump();
    reopened.send_queued();

    assert!(
        reopened
            .review
            .has_inline_widgets(sid, review::CHANGES_STAGED, "src/lib.rs")
    );
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));

    // Confirmar "Enviar" na faixa da fila executa "primeira" sob seu Msg::User existente.
    let _ = run_frame(&ctx, 0.1, |ui| {
        reopened.work_strip(ui, sid);
    });
    let release_pos = {
        let out = run_frame(&ctx, 0.35, |ui| {
            reopened.work_strip(ui, sid);
        });
        let update = out.platform_output.accesskit_update.expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label().is_some_and(|l| l == "Enviar")
            })
            .and_then(|(_, n)| n.bounds())
            .expect("botão Enviar da fila");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, release_pos, 0.4, |ui| {
        reopened.work_strip(ui, sid);
    });
    assert!(!reopened.queue_held.contains(&sid));
    reopened.send_queued();
    let t0 = Instant::now();
    while (reopened.busy(sid) || !reopened.closing.is_empty())
        && t0.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }

    // Agora o rascunho preservado no composer pode ser enviado em um turno separado.
    reopened.submit_composer();
    let t1 = Instant::now();
    while (reopened.busy(sid) || !reopened.closing.is_empty())
        && t1.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }

    let msgs = &reopened.store.session(sid).unwrap().messages;
    let turns: Vec<(&str, Vec<&str>)> = {
        let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
        for m in msgs {
            match m {
                Msg::User { text, .. } => out.push((text.as_str(), Vec::new())),
                Msg::Assistant { text } => {
                    if let Some(last) = out.last_mut() {
                        last.1.push(text.as_str());
                    }
                }
                _ => {}
            }
        }
        out
    };
    assert_eq!(turns.len(), 2, "{msgs:?}");
    assert_eq!(turns[0].0, "primeira");
    assert!(turns[0].1.contains(&"Recebi: primeira"), "{turns:?}");
    assert_eq!(turns[1].0, "segunda");
    assert!(turns[1].1.contains(&"Recebi: segunda"), "{turns:?}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stopping_waiting_swarm_session_does_not_leak_halted_into_next_turn() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::engine::Host;
    use crate::swarm::mentions::{COORDINATOR, Mention, Via};
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    let pump_until = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(app) && Instant::now() < deadline {
            app.pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(done(app), "condição não atingida no prazo");
    };

    let (mut app, coord_sid, dir) = mock_app("swarm-stop-waiting");
    app.swarm.root = dir.join("swarms");
    assert!(app.swarm_on_send(coord_sid, "/swarm test").is_some());
    let swarm_id = app
        .store
        .session(coord_sid)
        .unwrap()
        .swarm
        .clone()
        .unwrap()
        .id;
    let worker_spec = MemberSpec {
        name: "worker".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Mock,
        workspace: Workspace::Same,
        readonly: false,
        with: String::new(),
        channels: Vec::new(),
    };
    let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();
    {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        let board = Board::at(&eng.dir);
        board
            .append(Entry::control(
                APP,
                Control::Add {
                    member: MemberSpec {
                        session_id: worker_sid,
                        ..worker_spec
                    },
                },
            ))
            .unwrap();
        eng.poll(&mut app).unwrap();
        // Simula um turno anterior já concluído para armar o vigia de silêncio e ter menção não lida.
        let (h, tx) = crate::slim::scripted_run();
        app.runs.insert(worker_sid, h);
        tx.send(AgentEvent::Done {
            summary: "ok".into(),
            is_error: false,
        })
        .unwrap();
        drop(tx);
        app.swarm.engines.insert(swarm_id.clone(), eng);
    }
    pump_until(&mut app, &|a| !a.runs.contains_key(&worker_sid));
    {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        assert!(
            eng.idle_tick(&mut app, Instant::now()).is_some(),
            "vigia de silêncio deve estar armado após turno normal"
        );
        Board::at(&eng.dir)
            .append(Entry::post(
                COORDINATOR,
                "@worker antes do stop",
                vec![Mention {
                    to: "worker".into(),
                    via: Via::Name,
                }],
            ))
            .unwrap();
        app.swarm.engines.insert(swarm_id.clone(), eng);
    }

    // 1. O turno anterior ainda fecha em `closing`; um novo prompt fica retido em `waiting`.
    let (close_h, close_tx) = crate::slim::scripted_run();
    app.closing
        .insert(worker_sid, (close_h, Some(Instant::now())));
    Host::send(&mut app, worker_sid, "tarefa pendente");
    assert!(app.waiting.contains_key(&worker_sid));
    assert!(!app.runs.contains_key(&worker_sid));

    // 2. Parar a sessão em `waiting` limpa a espera, estaciona o membro e não vaza `halted`.
    app.stop(worker_sid);
    assert!(!app.waiting.contains_key(&worker_sid));
    assert!(!app.swarm.halted.contains(&worker_sid));
    {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        assert!(
            eng.idle_tick(&mut app, Instant::now()).is_none(),
            "stop em waiting deve desarmar o vigia de silêncio via halted()"
        );
        eng.poll(&mut app).unwrap();
        assert!(
            !app.busy(worker_sid),
            "stop em waiting deve estacionar o membro em roster.head"
        );
        app.swarm.engines.insert(swarm_id.clone(), eng);
    }

    // Quando o handle antigo em `closing` enfim sai, `drain_runs` limpa `closing` sem vazar `halted`.
    close_tx
        .send(AgentEvent::Exited {
            code: Some(0),
            stderr_tail: String::new(),
        })
        .unwrap();
    drop(close_tx);
    pump_until(&mut app, &|a| a.closing.is_empty());
    assert!(!app.swarm.halted.contains(&worker_sid));

    // 3. No próximo turno, o término deve chamar `turn_ended` (não `halted`).
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(worker_sid, h);
    tx.send(AgentEvent::Exited {
        code: Some(1),
        stderr_tail: "boom".into(),
    })
    .unwrap();
    drop(tx);
    app.swarm.polled = None;
    pump_until(&mut app, &|a| !a.runs.contains_key(&worker_sid));

    let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
    assert!(
        eng.failure("worker").is_some(),
        "turn_ended deve registrar falha do worker"
    );
    assert!(
        eng.entries.iter().any(|e| e
            .text
            .contains("@coordinator member worker's turn ended with an error")),
        "turn_ended deve avisar o coordenador: {:?}",
        eng.entries
    );
    // Limpa o turno do coordenador que `poll` acordou para verificar `idle_tick` ou `quiet`.
    app.stop(coord_sid);
    for (_, h) in app.runs.drain() {
        h.stop();
    }
    assert!(
        eng.idle_tick(&mut app, Instant::now()).is_some(),
        "turn_ended deve manter o vigia de silêncio armado"
    );
    app.swarm.engines.insert(swarm_id, eng);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn take_to_terminal_recreates_stale_cwd_pty_before_next_frame() {
    let dir = crate::util::TestDir::new("take-to-terminal-cwd");
    let dir_a = dir.path().join("main");
    let dir_b = dir.path().join("worktree");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let dir_a_canon = std::fs::canonicalize(&dir_a).unwrap_or(dir_a);
    let dir_b_canon = std::fs::canonicalize(&dir_b).unwrap_or(dir_b);

    let mut st = Store::default();
    let pid = st.add_project("p", dir_a_canon.clone(), AgentKind::Mock, Autonomy::Edit);
    let s1 = st.add_session(pid);
    let s2 = st.add_session(pid);
    {
        let s = st.session_mut(s2).unwrap();
        s.cwd = Some(dir_b_canon.clone());
        s.work = Some(crate::swarm::worktree::Work {
            kind: crate::swarm::roster::Workspace::Copy,
            root: dir_b_canon.clone(),
            cwd: dir_b_canon.clone(),
            branch: "slim/wt-term".into(),
            base: "deadbeef".into(),
            landed: String::new(),
        });
    }
    st.selected_session = Some(s1);
    st.settings.show_workspace = true;

    let mut app = App::new(st, None, None);
    app.ws.tab = Some(WsTab::Terminal);

    let ctx = headless();
    let mut t = 0.0;
    let mut step = |app: &mut App| {
        t += 0.05;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
    };

    // 1. Abre a aba Terminal em `s1` (`dir_a`).
    step(&mut app);
    assert_eq!(app.term.sessions[&pid].len(), 1);
    assert_eq!(app.term.sessions[&pid][0].cwd, dir_a_canon);

    // 2. Esconde o terminal, muda para `s2` (`dir_b`) e aciona "Abrir no terminal".
    app.store.settings.show_workspace = false;
    app.store.selected_session = Some(s2);
    app.take_to_terminal("echo hello".into());

    assert_eq!(app.term.sessions[&pid].len(), 1);
    assert_eq!(app.term.sessions[&pid][0].cwd, dir_b_canon);
    assert_eq!(
        app.term.sessions[&pid][0].pending_text(),
        Some("echo hello")
    );
    let spawned_id = app.term.sessions[&pid][0].id;

    // 3. No quadro seguinte, `terminal_tab` mantém o mesmo PTY de `dir_b` e envia o comando.
    step(&mut app);
    assert_eq!(app.term.sessions[&pid].len(), 1);
    assert_eq!(app.term.sessions[&pid][0].cwd, dir_b_canon);
    assert_eq!(app.term.sessions[&pid][0].id, spawned_id);
    assert!(app.term.sessions[&pid][0].pending_text().is_none());
}

#[test]
fn submit_composer_early_return_commands_preserve_queue_held_and_waiting_label() {
    // Caso A: fila pausada sem `waiting_held` — comandos que retornam cedo sem iniciar turno
    // não podem soltar `queue_held` nem disparar `queued`.
    let (mut app, sid, dir) = mock_app("early-cmd-queue-held");
    app.store.selected_session = Some(sid);
    app.queued.insert(sid, vec!["follow up".into()]);
    app.queue_held.insert(sid);

    for cmd in [
        "/help",
        "/jobs",
        "/mode plan",
        "/prompt-audit",
        "/subagents",
        "!ls",
        "/compact",
    ] {
        app.composer = cmd.into();
        app.submit_composer();
        app.pump();
        app.send_queued();
        assert!(
            app.queue_held.contains(&sid),
            "{cmd} não deve soltar queue_held"
        );
        assert_eq!(
            app.queued.get(&sid).map(Vec::as_slice),
            Some(["follow up".to_string()].as_slice()),
            "{cmd} não deve disparar a fila pausada"
        );
        assert!(!app.busy(sid), "{cmd} não deve iniciar execução");
    }

    // Mensagem normal volta a iniciar um turno e libera `queue_held` para a fila seguir depois.
    app.composer = "nova".into();
    app.submit_composer();
    assert!(!app.queue_held.contains(&sid));
    let t0 = Instant::now();
    while (app.busy(sid) || !app.closing.is_empty() || app.queued.contains_key(&sid))
        && t0.elapsed() < Duration::from_secs(10)
    {
        app.pump();
        app.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!app.queued.contains_key(&sid));

    // Caso B: `waiting_held` restaurado preserva o rótulo original na bandeja mesmo após
    // `push_command` (como `/jobs`) e comandos imediatos no composer mantêm tudo pausado.
    let (mut app2, sid2, dir2) = mock_app("waiting-held-label-cmd");
    app2.closing.insert(
        sid2,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app2.send(sid2, "/subagents checar".into());
    app2.enqueue(sid2, "depois".into());
    app2.sync_saved_queues();
    if let Some((h, _)) = app2.closing.remove(&sid2) {
        h.stop();
    }
    let saved: Store = serde_json::from_str(&serde_json::to_string(&app2.store).unwrap()).unwrap();
    let mut reopened = App::new(saved, None, None);
    reopened.store.selected_session = Some(sid2);
    reopened.push_command(sid2, "/jobs".into());

    let chip = reopened.queue_chip(sid2).expect("chip de fila pausada");
    assert!(
        chip.text.contains("/subagents checar"),
        "chip deve manter o rótulo do waiting_held: {}",
        chip.text
    );
    assert!(
        !chip.text.contains("/jobs"),
        "push_command posterior não deve sobrescrever rótulo: {}",
        chip.text
    );

    for cmd in ["/help", "/subagents"] {
        reopened.composer = cmd.into();
        reopened.submit_composer();
        reopened.pump();
        reopened.send_queued();
        assert!(reopened.waiting_held.contains_key(&sid2));
        assert!(reopened.queue_held.contains(&sid2));
        assert_eq!(
            reopened.queued.get(&sid2).map(Vec::as_slice),
            Some(["depois".to_string()].as_slice())
        );
    }

    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
}

#[test]
fn rewind_turn_dialog_clears_queued_and_queue_held() {
    use slim_core::session::{
        DurableRecord, DurableRepo, DurableSessionHeader, Effect, JsonlRepo, ManualExecutor,
        ManualRunSpec, ProviderResponse, drive_manual, list_turns,
    };

    struct Answer;
    impl ManualExecutor for Answer {
        type Error = &'static str;
        fn execute(&mut self, effect: &Effect) -> Result<ProviderResponse, Self::Error> {
            let Effect::ProviderRequest { id, .. } = effect;
            Ok(ProviderResponse::new(format!("answer {id:?}"), None))
        }
    }

    let dir = std::env::temp_dir().join(format!(
        "slim-desktop-rewind-queue-{}-{}",
        std::process::id(),
        store::now_ms()
    ));
    let sessions_dir = dir.join(".slim").join("sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let sess_path = sessions_dir.join("sess-1.jsonl");
    let hdr = DurableSessionHeader::new("sess-1", "1", dir.to_string_lossy(), None, None);
    let mut repo = JsonlRepo::create(&sess_path, hdr).unwrap();
    let mut exec = Answer;
    for prompt in ["turno 1", "turno 2"] {
        let first_seq = repo.next_seq().unwrap();
        let op = format!("resume-sess-1-{first_seq}");
        let mut spec = ManualRunSpec::new(
            op.clone(),
            format!("{op}-attempt"),
            format!("{op}-input"),
            format!("{op}-assistant"),
            prompt,
            first_seq,
        );
        if let Some(parent) = repo.records().iter().rev().find_map(|r| match r {
            DurableRecord::Entry { entry, .. } => Some(entry.entry_id.clone()),
            _ => None,
        }) {
            spec = spec.with_parent_entry_id(parent);
        }
        let _ = drive_manual(&mut repo, &mut exec, spec);
    }
    let turns = list_turns(&sess_path).unwrap();
    assert_eq!(turns.len(), 2);

    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    {
        let s = st.session_mut(sid).unwrap();
        s.agent_session = Some("sess-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.messages = vec![
            Msg::User {
                text: "turno 1".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Assistant {
                text: "resp 1".into(),
            },
            Msg::User {
                text: "turno 2".into(),
                at_ms: 2,
                model: String::new(),
            },
            Msg::Assistant {
                text: "resp 2".into(),
            },
        ];
    }

    let mut app = App::new(st, None, None);
    app.queued.insert(sid, vec!["stale followup".into()]);
    app.queue_held.insert(sid);
    assert!(app.queue_chip(sid).is_some());

    let ctx = headless();
    ctx.enable_accesskit();
    app.dlg.dialog = Some(Dialog::RewindTurn {
        sid,
        msg_idx: 2,
        first_seq: turns[1].first_seq,
        prompt: "turno 2".into(),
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
    let pos = egui::pos2(
        ((btn.x0 + btn.x1) * 0.5) as f32,
        ((btn.y0 + btn.y1) * 0.5) as f32,
    );
    click_at(&ctx, pos, 0.6, |ui| app.dialogs(ui.ctx()));

    assert!(
        app.dlg.dialog.is_none(),
        "RewindTurn deve fechar após confirmar"
    );
    assert!(
        !app.queued.contains_key(&sid),
        "RewindTurn deve limpar queued"
    );
    assert!(
        !app.queue_held.contains(&sid),
        "RewindTurn deve limpar queue_held"
    );
    assert!(
        app.queue_chip(sid).is_none(),
        "queue_chip deve sumir após rewind"
    );
    assert_eq!(app.composer, "turno 2");
    assert_eq!(app.store.session(sid).unwrap().messages.len(), 2);

    // Submeter o prompt restaurado não deve disparar mensagens da fila descartada.
    app.send_queued();
    assert!(!app.busy(sid));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn non_composer_triggers_cannot_bypass_waiting_held() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, sid, dir) = mock_app("waiting-held-triggers");
    {
        let s = app.store.session_mut(sid).unwrap();
        s.messages = vec![
            Msg::User {
                text: "anterior".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Tool {
                id: "t1".into(),
                name: "Bash".into(),
                input: r#"{"command":"false"}"#.into(),
                output: Some("boom".into()),
                is_error: true,
                started_ms: 1,
                ended_ms: 2,
            },
            Msg::Assistant {
                text: "falhou".into(),
            },
            Msg::Status {
                text: "Erro ao executar".into(),
                is_error: true,
                at_ms: 3,
            },
        ];
    }
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app.send(sid, "primeira".into());
    app.sync_saved_queues();
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }

    let saved: Store = serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
    let mut reopened = App::new(saved, None, None);
    reopened.store.selected_session = Some(sid);
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));
    let msg_count_before = reopened.store.session(sid).unwrap().messages.len();

    // 1. Chamadas diretas (`send`, `compact`) não podem furar a fila `waiting_held`.
    reopened.send(sid, "retry".into());
    assert!(!reopened.compact(sid, "/compact".into(), String::new()));
    assert_eq!(
        reopened.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&sid));
    assert!(!reopened.busy(sid));
    assert_eq!(
        reopened.store.session(sid).unwrap().messages.len(),
        msg_count_before
    );
    assert!(
        reopened
            .toasts
            .iter()
            .any(|t| t.msg.contains("fila pausada"))
    );

    // 2. Gatilhos na conversa (Retry do cartão de erro, "Pedir para corrigir") e no Contexto
    //    ("Compactar conversa (/compact)") ficam ocultos/desabilitados enquanto `waiting_held` existe.
    let out_tr = run_frame(&ctx, 0.1, |ui| reopened.transcript(ui, sid));
    let tr_nodes = out_tr
        .platform_output
        .accesskit_update
        .expect("accesskit transcript")
        .nodes;
    assert!(
        !tr_nodes.iter().any(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && matches!(
                    n.label(),
                    Some("Tentar de novo") | Some("Pedir para corrigir")
                )
        }),
        "transcript não deve oferecer Retry nem Pedir para corrigir com waiting_held"
    );

    let out_ctx = run_frame(&ctx, 0.2, |ui| reopened.context_tab(ui));
    let compact_btn = out_ctx
        .platform_output
        .accesskit_update
        .expect("accesskit context_tab")
        .nodes
        .into_iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Compactar conversa (/compact)")
        })
        .and_then(|(_, n)| n.bounds())
        .expect("botão Compactar conversa (/compact)");
    let compact_pos = egui::pos2(
        ((compact_btn.x0 + compact_btn.x1) * 0.5) as f32,
        ((compact_btn.y0 + compact_btn.y1) * 0.5) as f32,
    );
    click_at(&ctx, compact_pos, 0.3, |ui| reopened.context_tab(ui));
    assert_eq!(
        reopened.store.session(sid).unwrap().messages.len(),
        msg_count_before
    );
    assert!(!reopened.busy(sid));

    // 3. `context_notice` também omite "Resumir" com `waiting_held` ativo.
    let (mut slim_app, _, slim_sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = slim_app.store.session_mut(slim_sid).unwrap();
        s.agent_session = Some("slim-live-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }
    slim_app.waiting_held.insert(slim_sid, "primeira".into());
    slim_app.queue_held.insert(slim_sid);
    let _ = run_frame(&ctx, 0.4, |ui| slim_app.context_notice(ui, slim_sid));
    let out_notice = run_frame(&ctx, 0.9, |ui| slim_app.context_notice(ui, slim_sid));
    let notice_nodes = out_notice
        .platform_output
        .accesskit_update
        .expect("accesskit context_notice")
        .nodes;
    assert!(
        !notice_nodes
            .iter()
            .any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Resumir")),
        "context_notice não deve renderizar Resumir com waiting_held"
    );

    // 4. Soltar `queue_held` e bombear executa "primeira" no próprio turno dela.
    reopened.queue_held.remove(&sid);
    reopened.send_queued();
    let t0 = Instant::now();
    while (reopened.busy(sid) || !reopened.closing.is_empty())
        && t0.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    let msgs = &reopened.store.session(sid).unwrap().messages;
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: primeira")),
        "primeira deve rodar após liberar a fila: {msgs:?}"
    );
    assert_eq!(
        msgs.iter()
            .filter(|m| matches!(m, Msg::User { .. }))
            .count(),
        2
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stop_in_waiting_parks_non_swarm_prompt_in_waiting_held_and_recovers() {
    let (mut app, sid, dir) = mock_app("stop-waiting-non-swarm");
    app.store.selected_session = Some(sid);
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );

    app.composer = "primeira".into();
    app.submit_composer();
    assert_eq!(app.waiting.get(&sid).map(String::as_str), Some("primeira"));
    assert!(app.busy(sid));

    app.enqueue(sid, "segunda".into());
    app.stop(sid);

    assert!(!app.waiting.contains_key(&sid));
    assert!(!app.busy(sid));
    assert!(app.queue_held.contains(&sid));
    assert_eq!(
        app.waiting_held.get(&sid).map(String::as_str),
        Some("primeira")
    );
    assert_eq!(
        app.waiting_held_labels.get(&sid).map(String::as_str),
        Some("primeira")
    );
    let chip = app.queue_chip(sid).expect("chip da fila pausada");
    assert_eq!(chip.text, "Na fila · pausada · primeira");

    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }
    app.queue_held.remove(&sid);
    app.send_queued();
    let t0 = Instant::now();
    while (app.busy(sid)
        || !app.closing.is_empty()
        || app.waiting_held.contains_key(&sid)
        || app.queued.contains_key(&sid))
        && t0.elapsed() < Duration::from_secs(10)
    {
        app.pump();
        app.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }

    let msgs = &app.store.session(sid).unwrap().messages;
    let user_texts: Vec<&str> = msgs
        .iter()
        .filter_map(|m| match m {
            Msg::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(user_texts, vec!["primeira", "segunda"], "{msgs:?}");
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: primeira")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: segunda")),
        "{msgs:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn transcript_retry_and_fix_request_release_queue_held_when_turn_starts() {
    let ctx = headless();
    ctx.enable_accesskit();

    let drain = |app: &mut App, sid: u64| {
        let t0 = Instant::now();
        while (app.busy(sid) || !app.closing.is_empty() || app.queued.contains_key(&sid))
            && t0.elapsed() < Duration::from_secs(10)
        {
            app.pump();
            app.send_queued();
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    // Caso 1: "Tentar de novo" no cartão de erro com apenas `queued` + `queue_held` (sem `waiting_held`)
    // deve soltar `queue_held` quando `send_inner` inicia o turno para a fila seguir depois.
    let (mut app, sid, dir) = mock_app("transcript-retry-releases-queue-held");
    app.store.selected_session = Some(sid);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.messages = vec![
            Msg::User {
                text: "tenta".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Status {
                text: "Erro ao executar".into(),
                is_error: true,
                at_ms: 2,
            },
        ];
    }
    app.queued.insert(sid, vec!["na fila".into()]);
    app.queue_held.insert(sid);

    let retry_pos = {
        let out = run_frame(&ctx, 0.1, |ui| app.transcript(ui, sid));
        let nodes = out
            .platform_output
            .accesskit_update
            .expect("accesskit retry")
            .nodes;
        let b = nodes
            .into_iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button && n.label() == Some("Tentar de novo")
            })
            .and_then(|(_, n)| n.bounds())
            .expect("botão Tentar de novo");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, retry_pos, 0.2, |ui| app.transcript(ui, sid));
    assert!(app.busy(sid), "retry deve iniciar novo turno");
    assert!(
        !app.queue_held.contains(&sid),
        "retry bem-sucedido deve soltar queue_held"
    );
    drain(&mut app, sid);
    assert!(!app.queued.contains_key(&sid));
    let msgs = &app.store.session(sid).unwrap().messages;
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: na fila")),
        "item da fila deve rodar após o retry: {msgs:?}"
    );

    // Caso 2: "Pedir para corrigir" em passo que falhou com `queued` + `queue_held`
    // também deve soltar `queue_held` quando `send_inner` inicia o turno.
    let (mut app2, sid2, dir2) = mock_app("transcript-fix-releases-queue-held");
    app2.store.selected_session = Some(sid2);
    app2.store.settings.reduce_motion = true;
    {
        let s = app2.store.session_mut(sid2).unwrap();
        s.messages = vec![
            Msg::User {
                text: "roda".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Tool {
                id: "t1".into(),
                name: "Bash".into(),
                input: r#"{"command":"false"}"#.into(),
                output: Some("exit 1\nboom".into()),
                is_error: true,
                started_ms: 1,
                ended_ms: 2,
            },
        ];
    }
    app2.queued.insert(sid2, vec!["depois do fix".into()]);
    app2.queue_held.insert(sid2);

    let work_hdr_pos = {
        let out = run_frame(&ctx, 0.3, |ui| app2.transcript(ui, sid2));
        let nodes = out
            .platform_output
            .accesskit_update
            .expect("accesskit work header")
            .nodes;
        let b = nodes
            .into_iter()
            .find(|(_, n)| {
                n.label()
                    .is_some_and(|l| l.contains("passo falhou") || l.contains("passos falharam"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("cabeçalho do bloco de passos");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, work_hdr_pos, 0.35, |ui| app2.transcript(ui, sid2));
    let _ = run_frame(&ctx, 0.4, |ui| app2.transcript(ui, sid2));

    let fix_pos = {
        let out = run_frame(&ctx, 1.0, |ui| app2.transcript(ui, sid2));
        let nodes = out
            .platform_output
            .accesskit_update
            .expect("accesskit fix")
            .nodes;
        let b = nodes
            .into_iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some("Pedir para corrigir")
            })
            .and_then(|(_, n)| n.bounds())
            .expect("botão Pedir para corrigir");
        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
    };
    click_at(&ctx, fix_pos, 1.05, |ui| app2.transcript(ui, sid2));
    assert!(
        app2.busy(sid2),
        "Pedir para corrigir deve iniciar novo turno"
    );
    assert!(
        !app2.queue_held.contains(&sid2),
        "Pedir para corrigir bem-sucedido deve soltar queue_held"
    );
    drain(&mut app2, sid2);
    assert!(!app2.queued.contains_key(&sid2));
    let msgs2 = &app2.store.session(sid2).unwrap().messages;
    assert!(
        msgs2
            .iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: depois do fix")),
        "item da fila deve rodar após Pedir para corrigir: {msgs2:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
}

#[test]
fn turn_file_marks_syncs_ws_dir_across_worktrees_when_panel_closed() {
    let dir = crate::util::TestDir::new("turn-marks-worktree-sync");
    let proj_dir = dir.path().join("proj");
    let wt_dir = dir.path().join("lanes/s-2");
    std::fs::create_dir_all(proj_dir.join("src")).unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {:?}", out);
    };
    git(&proj_dir, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Pessoa"),
        ("user.email", "pessoa@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&proj_dir, &["config", k, v]);
    }
    std::fs::write(proj_dir.join("src/a.rs"), "pub fn a() {}\n").unwrap();
    git(&proj_dir, &["add", "-A"]);
    git(&proj_dir, &["commit", "-q", "-m", "seed"]);

    let work = crate::swarm::worktree::create(
        &proj_dir,
        &wt_dir,
        "slim/s-2",
        crate::swarm::roster::Workspace::Copy,
    )
    .expect("worktree criado");
    // Mesmo arquivo relativo modificado no checkout principal e no worktree da sessão B.
    std::fs::write(proj_dir.join("src/a.rs"), "pub fn a() { let _ = 1; }\n").unwrap();
    std::fs::write(wt_dir.join("src/a.rs"), "pub fn a() { let _ = 2; }\n").unwrap();

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    st.settings.show_workspace = true;
    let pid = st.add_project("P", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid_a = st.add_session(pid);
    let sid_b = st.add_session(pid);
    if let Some(s) = st.session_mut(sid_b) {
        s.cwd = Some(work.cwd.clone());
        s.work = Some(work);
    }
    st.selected_session = Some(sid_a);

    let ctx = headless();
    let mut app = App::new(st, None, None);
    let mut t = 0.0;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        t += 0.05;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
        if app.ws.dir.as_deref() == Some(proj_dir.as_path())
            && app.ws.changes.loaded
            && app
                .ws
                .changes
                .changed
                .contains_key(&proj_dir.join("src/a.rs"))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timeout aguardando git_status da sessão A"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // Fecha o painel do projeto e troca para a sessão B (mesmo projeto, outro worktree).
    app.store.settings.show_workspace = false;
    app.select_session(sid_b);
    t += 0.05;
    let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
    out.textures_delta.clear();

    let files = [TurnFile {
        path: "src/a.rs".into(),
        added: 1,
        removed: 0,
        counted: true,
    }];
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut marks = Vec::new();
    loop {
        t += 0.05;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| {
            marks = app.turn_file_marks(ui.ctx(), sid_b, &files);
        });
        out.textures_delta.clear();
        if app.ws.dir.as_deref() == Some(wt_dir.as_path()) && app.ws.changes.loaded {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timeout aguardando git_status da sessão B em {:?}",
            app.ws.dir
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(app.ws.dir.as_deref(), Some(wt_dir.as_path()));
    assert!(
        app.ws
            .changes
            .changed
            .contains_key(&wt_dir.join("src/a.rs")),
        "changed deve usar o caminho do worktree, não o checkout principal: {:?}",
        app.ws.changes.changed
    );
    assert!(
        marks.first().is_some_and(Option::is_some),
        "turn_file_marks deve retornar Some(GitMark) para o arquivo no worktree"
    );
}

#[test]
fn workspace_shortcuts_and_palette_switch_project_before_mutating_ws() {
    let dir = crate::util::TestDir::new("ws-shortcuts-cross-project");
    let dir_a = dir.path().join("a");
    let dir_b = dir.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    st.settings.show_workspace = true;
    let pid_a = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
    let pid_b = st.add_project("B", dir_b.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid_a = st.add_session(pid_a);
    let sid_b = st.add_session(pid_b);
    st.selected_session = Some(sid_b);

    let ctx = headless();
    let mut app = App::new(st, None, None);
    let t = std::cell::Cell::new(0.0);
    let next_t = || {
        let v = t.get() + 0.05;
        t.set(v);
        v
    };
    let mut step = |app: &mut App, events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(input(next_t(), events), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    let key = |k: Key, modifiers: egui::Modifiers| egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };

    // Visita B em Mudanças, depois A em Contexto; fecha o painel e volta para B.
    app.ws.tab = Some(WsTab::Changes);
    step(&mut app, Vec::new());
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Changes));

    app.select_session(sid_a);
    step(&mut app, Vec::new());
    app.ws.tab = Some(WsTab::Context);
    step(&mut app, Vec::new());
    assert_eq!(app.ws.project, Some(pid_a));
    assert_eq!(app.ws.tab, Some(WsTab::Context));
    assert_eq!(
        app.ws_saved.get(&pid_b).and_then(|w| w.tab),
        Some(WsTab::Changes)
    );

    let reset_closed_on_b = |app: &mut App, step: &mut dyn FnMut(&mut App, Vec<egui::Event>)| {
        app.select_session(sid_a);
        app.store.settings.show_workspace = true;
        step(app, Vec::new());
        app.ws.tab = Some(WsTab::Context);
        step(app, Vec::new());
        app.store.settings.show_workspace = false;
        step(app, Vec::new());
        app.select_session(sid_b);
        step(app, Vec::new());
        assert_eq!(app.ws.project, Some(pid_a));
    };

    // 1. ⌘J abre Terminal em B (com focus_term = true) sem corromper WsTab::Context salvo em A.
    reset_closed_on_b(&mut app, &mut step);
    let mut out = ctx.run_ui(
        input(next_t(), vec![key(Key::J, egui::Modifiers::COMMAND)]),
        |ui| app.shortcuts(ui.ctx()),
    );
    out.textures_delta.clear();
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Terminal));
    assert!(app.ws.focus_term);
    assert_eq!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Context)
    );
    assert!(!app.ws_saved.get(&pid_a).is_some_and(|w| w.focus_term));
    step(&mut app, Vec::new());
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Terminal));

    // 2. ⌘⇧O abre Arquivos com foco no filtro em B sem corromper A.
    reset_closed_on_b(&mut app, &mut step);
    let mut out = ctx.run_ui(
        input(
            next_t(),
            vec![key(
                Key::O,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            )],
        ),
        |ui| app.shortcuts(ui.ctx()),
    );
    out.textures_delta.clear();
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Files));
    assert!(app.ws.tree.focus_filter);
    assert_eq!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Context)
    );
    step(&mut app, Vec::new());
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Files));

    // 3. ⌘⇧2 abre Mudanças em B sem corromper A.
    reset_closed_on_b(&mut app, &mut step);
    step(
        &mut app,
        vec![key(
            Key::Num2,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        )],
    );
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Changes));
    assert_eq!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Context)
    );

    // 4. Command Palette (`PalAct::WsTab(WsTab::Terminal)`) abre Terminal em B sem corromper A.
    reset_closed_on_b(&mut app, &mut step);
    step(&mut app, vec![key(Key::P, egui::Modifiers::COMMAND)]);
    assert!(matches!(
        app.dlg.dialog,
        Some(Dialog::CommandPalette { .. })
    ));
    step(&mut app, vec![egui::Event::Text("Painel: Terminal".into())]);
    step(&mut app, vec![key(Key::Enter, egui::Modifiers::NONE)]);
    assert!(app.dlg.dialog.is_none());
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Terminal));
    assert_eq!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Context)
    );

    // 5. `open_ws_tab` (usado por `open_changes` no transcript) troca para B antes de mudar `ws.tab`.
    reset_closed_on_b(&mut app, &mut step);
    app.open_ws_tab(Some(pid_b), WsTab::Changes);
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Changes));
    assert_eq!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Context)
    );
}

#[test]
fn swarm_wake_cannot_bypass_waiting_held_and_stopped_member_still_wakes() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::cursors;
    use crate::swarm::engine::Host;
    use crate::swarm::mentions::{COORDINATOR, Mention, Via};
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    let (mut app, coord_sid, dir) = mock_app("swarm-waiting-held");
    app.swarm.root = dir.join("swarms");
    assert!(app.swarm_on_send(coord_sid, "/swarm test").is_some());
    let swarm_id = app
        .store
        .session(coord_sid)
        .unwrap()
        .swarm
        .clone()
        .unwrap()
        .id;
    let worker_spec = MemberSpec {
        name: "worker".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Mock,
        workspace: Workspace::Same,
        readonly: false,
        with: String::new(),
        channels: Vec::new(),
    };
    let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();
    let eng_dir = {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        let board = Board::at(&eng.dir);
        board
            .append(Entry::control(
                APP,
                Control::Add {
                    member: MemberSpec {
                        session_id: worker_sid,
                        ..worker_spec
                    },
                },
            ))
            .unwrap();
        eng.poll(&mut app).unwrap();
        let eng_dir = eng.dir.clone();
        app.swarm.engines.insert(swarm_id.clone(), eng);
        eng_dir
    };

    // 1. Deixa uma mensagem do worker retida em `waiting` enquanto `closing` fecha o turno anterior.
    app.closing.insert(
        worker_sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app.send(worker_sid, "primeira".into());
    assert_eq!(
        app.waiting.get(&worker_sid).map(String::as_str),
        Some("primeira")
    );
    app.sync_saved_queues();
    if let Some((h, _)) = app.closing.remove(&worker_sid) {
        h.stop();
    }

    // 2. Reabre o Store: `restore_queues` move `s.waiting` para `waiting_held` + `queue_held`.
    let saved: Store = serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
    let mut reopened = App::new(saved, None, None);
    reopened.swarm.root = dir.join("swarms");
    reopened.load_swarms();
    assert_eq!(
        reopened.waiting_held.get(&worker_sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&worker_sid));
    assert!(!reopened.busy(worker_sid));
    let msg_count_before = reopened.store.session(worker_sid).unwrap().messages.len();
    let cursor_before = cursors::load(&eng_dir, "worker");

    // 3. Menção no quadro e chamadas diretas a `Host::send` / `send_from_swarm` não podem furar `waiting_held`
    //    nem avançar o cursor de leitura.
    let mention_entry = Board::at(&eng_dir)
        .append(Entry::post(
            COORDINATOR,
            "@worker siga depois",
            vec![Mention {
                to: "worker".into(),
                via: Via::Name,
            }],
        ))
        .unwrap();
    {
        let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
        eng.poll(&mut reopened).unwrap();
        reopened.swarm.engines.insert(swarm_id.clone(), eng);
    }
    reopened.swarm_pump(&[], true);
    reopened.send_queued();
    Host::send(&mut reopened, worker_sid, "direto host");
    reopened.send_from_swarm(worker_sid, "direto swarm".into());

    assert_eq!(
        reopened.waiting_held.get(&worker_sid).map(String::as_str),
        Some("primeira")
    );
    assert!(reopened.queue_held.contains(&worker_sid));
    assert!(!reopened.busy(worker_sid));
    assert!(!reopened.swarm.rings.contains_key(&worker_sid));
    assert_eq!(
        reopened.store.session(worker_sid).unwrap().messages.len(),
        msg_count_before
    );
    assert_eq!(cursors::load(&eng_dir, "worker"), cursor_before);

    // `send_queued` também não pode drenar `swarm.rings` enquanto `waiting_held`, `queue_held` ou `closing` seguram a sessão.
    reopened
        .swarm
        .rings
        .insert(coord_sid, "ring bloqueado".into());
    reopened.queue_held.insert(coord_sid);
    reopened.send_queued();
    assert_eq!(
        reopened.swarm.rings.get(&coord_sid).map(String::as_str),
        Some("ring bloqueado")
    );
    reopened.queue_held.remove(&coord_sid);
    reopened.closing.insert(
        coord_sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    reopened.send_queued();
    assert_eq!(
        reopened.swarm.rings.get(&coord_sid).map(String::as_str),
        Some("ring bloqueado")
    );
    if let Some((h, _)) = reopened.closing.remove(&coord_sid) {
        h.stop();
    }
    reopened.swarm.rings.remove(&coord_sid);

    // 4. Soltar `queue_held` executa "primeira" primeiro e depois acorda `@worker` com a menção não lida
    //    em um segundo turno com seu próprio `Msg::User`.
    reopened.queue_held.remove(&worker_sid);
    let t0 = Instant::now();
    loop {
        reopened.pump();
        reopened.send_queued();
        if !reopened.busy(worker_sid)
            && !reopened.closing.contains_key(&worker_sid)
            && !reopened.waiting_held.contains_key(&worker_sid)
            && cursors::load(&eng_dir, "worker") >= mention_entry.n
        {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "worker não concluiu os dois turnos no prazo"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    let msgs = &reopened.store.session(worker_sid).unwrap().messages;
    let turns: Vec<(&str, Vec<&str>)> = {
        let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
        for m in msgs {
            match m {
                Msg::User { text, .. } => out.push((text.as_str(), Vec::new())),
                Msg::Assistant { text } => {
                    if let Some(last) = out.last_mut() {
                        last.1.push(text.as_str());
                    }
                }
                _ => {}
            }
        }
        out
    };
    assert_eq!(turns.len(), 2, "{msgs:?}");
    assert_eq!(turns[0].0, "primeira");
    assert!(turns[0].1.contains(&"Recebi: primeira"), "{turns:?}");
    assert!(
        turns[1].0.contains("@worker siga depois"),
        "segundo turno deve entregar menção não lida: {turns:?}"
    );
    assert!(
        turns[1]
            .1
            .iter()
            .any(|r| r.starts_with("Recebi: Board: 1 new message for you")),
        "{turns:?}"
    );

    // 5. Membro parado via `App::stop` sem fila manual (`waiting_held`/`queued` vazios)
    //    não cria `queue_held` órfão e continua acordável por uma nova menção no quadro.
    let (h, tx) = crate::slim::scripted_run();
    reopened.runs.insert(worker_sid, h);
    reopened.stop(worker_sid);
    assert!(!reopened.queue_held.contains(&worker_sid));
    assert!(!reopened.waiting_held.contains_key(&worker_sid));
    tx.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    drop(tx);
    let t1 = Instant::now();
    while (reopened.busy(worker_sid) || !reopened.closing.is_empty())
        && t1.elapsed() < Duration::from_secs(5)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!reopened.queue_held.contains(&worker_sid));

    let wake_after_stop = Board::at(&eng_dir)
        .append(Entry::post(
            COORDINATOR,
            "@worker volte apos stop",
            vec![Mention {
                to: "worker".into(),
                via: Via::Name,
            }],
        ))
        .unwrap();
    {
        let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
        eng.poll(&mut reopened).unwrap();
        reopened.swarm.engines.insert(swarm_id.clone(), eng);
    }
    assert!(reopened.busy(worker_sid));
    // Enquanto o turno retomado roda, um ring enfileirado deve drenar quando esse turno acabar.
    Host::send(&mut reopened, worker_sid, "ring durante retomada");
    assert!(reopened.swarm.rings.contains_key(&worker_sid));
    let t2 = Instant::now();
    while (reopened.busy(worker_sid)
        || !reopened.closing.is_empty()
        || !reopened.swarm.rings.is_empty()
        || cursors::load(&eng_dir, "worker") < wake_after_stop.n)
        && t2.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        reopened
            .store
            .session(worker_sid)
            .unwrap()
            .messages
            .iter()
            .any(
                |m| matches!(m, Msg::User { text, .. } if text.contains("@worker volte apos stop"))
            ),
        "membro parado sem waiting_held deve acordar com nova menção"
    );
    assert!(
        reopened
            .store
            .session(worker_sid)
            .unwrap()
            .messages
            .iter()
            .any(|m| matches!(m, Msg::User { text, .. } if text == "ring durante retomada")),
        "ring enfileirado após retomada de membro parado não deve ficar preso em queue_held"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn swarm_wake_cannot_bypass_queue_held_with_queued_messages() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::cursors;
    use crate::swarm::engine::Host;
    use crate::swarm::mentions::{COORDINATOR, Mention, Via};
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    let (mut app, coord_sid, dir) = mock_app("swarm-queue-held");
    app.swarm.root = dir.join("swarms");
    assert!(app.swarm_on_send(coord_sid, "/swarm test").is_some());
    let swarm_id = app
        .store
        .session(coord_sid)
        .unwrap()
        .swarm
        .clone()
        .unwrap()
        .id;
    let worker_spec = MemberSpec {
        name: "worker".into(),
        role: Role::Worker,
        role_line: String::new(),
        model: String::new(),
        created_by: COORDINATOR.into(),
        session_id: 0,
        agent: AgentKind::Mock,
        workspace: Workspace::Same,
        readonly: false,
        with: String::new(),
        channels: Vec::new(),
    };
    let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();
    let eng_dir = {
        let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
        let board = Board::at(&eng.dir);
        board
            .append(Entry::control(
                APP,
                Control::Add {
                    member: MemberSpec {
                        session_id: worker_sid,
                        ..worker_spec
                    },
                },
            ))
            .unwrap();
        eng.poll(&mut app).unwrap();
        let eng_dir = eng.dir.clone();
        app.swarm.engines.insert(swarm_id.clone(), eng);
        eng_dir
    };

    // 1. Caminho (a): `restore_queues` ao reabrir com `s.waiting == None` e `s.queued` não vazio.
    app.enqueue(worker_sid, "primeira na fila".into());
    app.sync_saved_queues();
    let saved: Store = serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
    let mut reopened = App::new(saved, None, None);
    reopened.swarm.root = dir.join("swarms");
    reopened.load_swarms();

    assert!(reopened.waiting_held.is_empty());
    assert!(reopened.queue_held.contains(&worker_sid));
    assert_eq!(
        reopened.queued.get(&worker_sid).map(Vec::as_slice),
        Some(&["primeira na fila".to_string()][..])
    );
    assert!(!reopened.busy(worker_sid));
    let msg_count_before = reopened.store.session(worker_sid).unwrap().messages.len();
    let cursor_before = cursors::load(&eng_dir, "worker");

    // Menção no quadro e chamadas diretas a `Host::send` / `send_from_swarm` não podem furar `queue_held`.
    let mention_entry = Board::at(&eng_dir)
        .append(Entry::post(
            COORDINATOR,
            "@worker siga depois da fila",
            vec![Mention {
                to: "worker".into(),
                via: Via::Name,
            }],
        ))
        .unwrap();
    {
        let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
        eng.poll(&mut reopened).unwrap();
        reopened.swarm.engines.insert(swarm_id.clone(), eng);
    }
    reopened.swarm_pump(&[], true);
    reopened.send_queued();
    Host::send(&mut reopened, worker_sid, "direto host");
    reopened.send_from_swarm(worker_sid, "direto swarm".into());

    assert!(!reopened.busy(worker_sid));
    assert!(reopened.queue_held.contains(&worker_sid));
    assert_eq!(
        reopened.queued.get(&worker_sid).map(Vec::as_slice),
        Some(&["primeira na fila".to_string()][..])
    );
    assert!(!reopened.swarm.rings.contains_key(&worker_sid));
    assert_eq!(
        reopened.store.session(worker_sid).unwrap().messages.len(),
        msg_count_before
    );
    assert_eq!(cursors::load(&eng_dir, "worker"), cursor_before);

    // Soltar `queue_held` executa `"primeira na fila"` antes de entregar a menção não lida.
    reopened.queue_held.remove(&worker_sid);
    let t0 = Instant::now();
    while (reopened.busy(worker_sid)
        || !reopened.closing.is_empty()
        || reopened.queued.contains_key(&worker_sid)
        || cursors::load(&eng_dir, "worker") < mention_entry.n)
        && t0.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(cursors::load(&eng_dir, "worker") >= mention_entry.n);

    let collect_turns = |app: &App| -> Vec<String> {
        app.store
            .session(worker_sid)
            .unwrap()
            .messages
            .iter()
            .filter_map(|m| match m {
                Msg::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    let turns_after_restore = collect_turns(&reopened);
    assert_eq!(turns_after_restore.len(), 2, "{turns_after_restore:?}");
    assert_eq!(turns_after_restore[0], "primeira na fila");
    assert!(
        turns_after_restore[1].contains("@worker siga depois da fila"),
        "{turns_after_restore:?}"
    );

    // 2. Caminho (b): `App::stop(worker_sid)` com `queued` não vazio mantém `queue_held` sem `waiting_held`.
    let (h, tx) = crate::slim::scripted_run();
    reopened.runs.insert(worker_sid, h);
    reopened.enqueue(worker_sid, "segunda na fila".into());
    reopened.stop(worker_sid);
    tx.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    drop(tx);
    let t1 = Instant::now();
    while (reopened.busy(worker_sid) || !reopened.closing.is_empty())
        && t1.elapsed() < Duration::from_secs(5)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(reopened.waiting_held.is_empty());
    assert!(reopened.queue_held.contains(&worker_sid));
    assert_eq!(
        reopened.queued.get(&worker_sid).map(Vec::as_slice),
        Some(&["segunda na fila".to_string()][..])
    );

    let msg_count_before_stop_wake = reopened.store.session(worker_sid).unwrap().messages.len();
    let cursor_before_stop_wake = cursors::load(&eng_dir, "worker");
    let second_mention = Board::at(&eng_dir)
        .append(Entry::post(
            COORDINATOR,
            "@worker siga apos stop",
            vec![Mention {
                to: "worker".into(),
                via: Via::Name,
            }],
        ))
        .unwrap();
    {
        let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
        eng.poll(&mut reopened).unwrap();
        reopened.swarm.engines.insert(swarm_id.clone(), eng);
    }
    reopened.swarm_pump(&[], true);
    reopened.send_queued();
    Host::send(&mut reopened, worker_sid, "direto host apos stop");
    reopened.send_from_swarm(worker_sid, "direto swarm apos stop".into());

    assert!(!reopened.busy(worker_sid));
    assert!(reopened.queue_held.contains(&worker_sid));
    assert_eq!(
        reopened.queued.get(&worker_sid).map(Vec::as_slice),
        Some(&["segunda na fila".to_string()][..])
    );
    assert!(!reopened.swarm.rings.contains_key(&worker_sid));
    assert_eq!(
        reopened.store.session(worker_sid).unwrap().messages.len(),
        msg_count_before_stop_wake
    );
    assert_eq!(cursors::load(&eng_dir, "worker"), cursor_before_stop_wake);

    reopened.queue_held.remove(&worker_sid);
    let t2 = Instant::now();
    while (reopened.busy(worker_sid)
        || !reopened.closing.is_empty()
        || reopened.queued.contains_key(&worker_sid)
        || cursors::load(&eng_dir, "worker") < second_mention.n)
        && t2.elapsed() < Duration::from_secs(10)
    {
        reopened.pump();
        reopened.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(cursors::load(&eng_dir, "worker") >= second_mention.n);

    let turns_after_stop = collect_turns(&reopened);
    assert_eq!(turns_after_stop.len(), 4, "{turns_after_stop:?}");
    assert_eq!(turns_after_stop[2], "segunda na fila");
    assert!(
        turns_after_stop[3].contains("@worker siga apos stop"),
        "{turns_after_stop:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn composer_running_paths_cannot_bypass_waiting_held_or_discard_drafts() {
    let ctx = headless();
    let (mut app, sid, dir) = mock_app("waiting-held-running-composer");
    app.store.selected_session = Some(sid);
    app.comp.skills_index = Some((dir.clone(), Instant::now(), std::sync::Arc::new(Vec::new())));

    // Pausa uma mensagem em `waiting_held` com `queue_held` ativo e depois marca a sessão
    // como ocupada por um run ativo (como `take_adopted` faria).
    app.waiting_held.insert(sid, "pausada".into());
    app.waiting_held_labels.insert(sid, "pausada".into());
    app.queue_held.insert(sid);
    let (h, _tx, steers) = crate::slim::scripted_run_with_steers();
    app.runs.insert(sid, h);
    assert!(app.busy(sid));

    let press = |app: &mut App, t: f64, ev: egui::Event| {
        let mut out = ctx.run_ui(input(t, vec![ev]), |ui| {
            app.composer_box(ui, Some(sid));
        });
        out.textures_delta.clear();
    };
    let key_ev = |key: Key, modifiers: egui::Modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };

    // Foca o campo no primeiro frame.
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        ui.memory_mut(|m| m.request_focus(composer_id()));
        app.composer_box(ui, Some(sid));
    });
    out.textures_delta.clear();

    // 1. Enter com texto normal e anexo: não pode limpar rascunho, soltar queue_held nem enfileirar.
    app.composer = "nova".into();
    app.comp.attachments = vec!["anexo.txt".into()];
    press(&mut app, 0.05, key_ev(Key::Enter, egui::Modifiers::NONE));
    assert_eq!(app.composer, "nova");
    assert_eq!(app.comp.attachments, vec!["anexo.txt".to_string()]);
    assert_eq!(
        app.waiting_held.get(&sid).map(String::as_str),
        Some("pausada")
    );
    assert!(app.queue_held.contains(&sid));
    assert!(!app.queued.contains_key(&sid));
    assert!(steers().is_empty());
    assert!(app.toasts.iter().any(|t| t.msg.contains("fila pausada")));

    // 2. Alt+Enter (`steer_now`) e Enter enquanto `awaits_subagents`: `steer` deve recusar.
    app.toasts.clear();
    press(&mut app, 0.10, key_ev(Key::Enter, egui::Modifiers::ALT));
    assert_eq!(app.composer, "nova");
    assert_eq!(app.comp.attachments, vec!["anexo.txt".to_string()]);
    assert!(app.waiting_held.contains_key(&sid));
    assert!(app.queue_held.contains(&sid));
    assert!(!app.queued.contains_key(&sid));
    assert!(steers().is_empty());
    assert!(app.toasts.iter().any(|t| t.msg.contains("fila pausada")));

    app.store
        .session_mut(sid)
        .unwrap()
        .messages
        .push(Msg::Tool {
            id: "sub-1".into(),
            name: "subagent".into(),
            input: "{}".into(),
            output: None,
            is_error: false,
            started_ms: 1,
            ended_ms: 0,
        });
    assert!(app.awaits_subagents(sid));
    app.toasts.clear();
    press(&mut app, 0.15, key_ev(Key::Enter, egui::Modifiers::NONE));
    assert_eq!(app.composer, "nova");
    assert_eq!(app.comp.attachments, vec!["anexo.txt".to_string()]);
    assert!(app.waiting_held.contains_key(&sid));
    assert!(app.queue_held.contains(&sid));
    assert!(!app.queued.contains_key(&sid));
    assert!(steers().is_empty());
    assert!(app.toasts.iter().any(|t| t.msg.contains("fila pausada")));
    app.store.session_mut(sid).unwrap().messages.clear();

    // 3. `!&` e comandos nativos (`/jobs`) não podem rodar nem descartar o rascunho.
    app.comp.attachments.clear();
    for cmd in ["!& echo 1", "/jobs"] {
        app.toasts.clear();
        assert_eq!(app.command_while_running(sid, cmd), Some(false));
        assert!(app.toasts.iter().any(|t| t.msg.contains("fila pausada")));
        app.toasts.clear();
        app.composer = cmd.into();
        press(&mut app, 0.20, key_ev(Key::Enter, egui::Modifiers::NONE));
        assert_eq!(app.composer, cmd, "{cmd} bloqueado deve preservar rascunho");
        assert!(app.waiting_held.contains_key(&sid));
        assert!(app.queue_held.contains(&sid));
        assert!(!app.queued.contains_key(&sid));
        assert!(
            !app.store
                .session(sid)
                .unwrap()
                .messages
                .iter()
                .any(|m| matches!(m, Msg::User { .. })),
            "{cmd} bloqueado não deve entrar na conversa"
        );
        assert!(app.toasts.iter().any(|t| t.msg.contains("fila pausada")));
    }

    if let Some(h) = app.runs.remove(&sid) {
        h.stop();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn context_notice_resumir_enqueues_compact_when_closing_or_waiting() {
    let ctx = headless();
    ctx.enable_accesskit();

    let click_resumir = |app: &mut App, sid: u64, t0: f64| {
        let _ = run_frame(&ctx, t0, |ui| app.context_notice(ui, sid));
        let out = run_frame(&ctx, t0 + 0.5, |ui| app.context_notice(ui, sid));
        let update = out
            .platform_output
            .accesskit_update
            .expect("accesskit update");
        let bounds = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some("Resumir") && node.role() == egui::accesskit::Role::Button
            })
            .and_then(|(_, node)| node.bounds())
            .expect("expected Resumir button");
        let center = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        click_at(&ctx, center, t0 + 0.6, |ui| app.context_notice(ui, sid));
    };

    // 1. Apenas `closing` (sem `runs`): "Resumir" deve enfileirar `/compact` sem erro.
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("slim-closing-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }
    app.closing.insert(
        sid,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );

    click_resumir(&mut app, sid, 0.0);

    assert!(
        !app.toasts
            .iter()
            .any(|t| t.msg.contains("O /compact espera esta execução acabar")),
        "closing não deve falhar com erro de execução ativa: {:?}",
        app.toasts.iter().map(|t| &t.msg).collect::<Vec<_>>()
    );
    assert_eq!(
        app.queued.get(&sid).map(Vec::as_slice),
        Some(["/compact".to_string()].as_slice()),
        "closing deve enfileirar /compact"
    );
    assert!(
        app.store.session(sid).unwrap().messages.is_empty(),
        "closing não deve registrar /compact antes do turno"
    );
    if let Some((h, _)) = app.closing.remove(&sid) {
        h.stop();
    }

    // 2. `closing` + `waiting`: "Resumir" deve enfileirar `/compact` depois de `waiting`.
    let (mut app2, _, sid2) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app2.store.session_mut(sid2).unwrap();
        s.agent_session = Some("slim-waiting-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }
    app2.closing.insert(
        sid2,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app2.waiting.insert(sid2, "proxima".into());

    click_resumir(&mut app2, sid2, 1.0);

    assert!(
        !app2
            .toasts
            .iter()
            .any(|t| t.msg.contains("O /compact espera esta execução acabar")),
        "waiting não deve falhar com erro de execução ativa"
    );
    assert_eq!(app2.waiting.get(&sid2).map(String::as_str), Some("proxima"));
    assert_eq!(
        app2.queued.get(&sid2).map(Vec::as_slice),
        Some(["/compact".to_string()].as_slice()),
        "waiting deve enfileirar /compact para rodar depois"
    );
    assert!(app2.store.session(sid2).unwrap().messages.is_empty());
    if let Some((h, _)) = app2.closing.remove(&sid2) {
        h.stop();
    }
}

#[test]
fn open_project_file_suffix_fallback_reads_target_project_ws_saved() {
    let dir = crate::util::TestDir::new("open-file-ws-saved");
    let dir_a = dir.path().join("a");
    let dir_b = dir.path().join("b");
    std::fs::create_dir_all(dir_a.join("src")).unwrap();
    std::fs::create_dir_all(dir_b.join("src")).unwrap();
    std::fs::write(dir_a.join("src/only_a.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(dir_b.join("src/nested.rs"), "pub fn b() {}\n").unwrap();

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    let pid_a = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
    let pid_b = st.add_project("B", dir_b.clone(), AgentKind::Slim, Autonomy::Edit);
    let _sid_a = st.add_session(pid_a);
    let sid_b = st.add_session(pid_b);

    let ctx = headless();
    let mut app = App::new(st, None, None);

    // Indexa o projeto B em `ws`, depois troca para A (movendo B para `ws_saved`).
    app.ws.project = Some(pid_b);
    app.ws.dir = Some(dir_b.clone());
    app.ws.tree.all_files = Some(vec!["src/nested.rs".into()]);

    app.switch_ws_project(pid_a);
    app.ws.dir = Some(dir_a.clone());
    app.ws.tree.all_files = Some(vec!["src/only_a.rs".into()]);

    // Com o painel fechado, `select_session(sid_b)` deixa `app.ws.project == Some(pid_a)`.
    app.store.settings.show_workspace = false;
    app.select_session(sid_b);
    assert_eq!(app.ws.project, Some(pid_a));

    // Um arquivo que só existe no índice de A não deve vazar para B nem trocar o projeto ativo.
    app.open_project_file(&ctx, sid_b, "only_a.rs");
    assert_eq!(app.ws.project, Some(pid_a));
    assert!(!app.store.settings.show_workspace);
    app.toasts.clear();

    // O fallback por sufixo deve consultar `ws_saved[&pid_b]` e abrir `dir_b/src/nested.rs`.
    app.open_project_file(&ctx, sid_b, "nested.rs");
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Files));
    assert!(app.store.settings.show_workspace);
    assert_eq!(
        app.ws.preview.file.as_deref(),
        Some(dir_b.join("src/nested.rs").as_path())
    );
    assert!(app.toasts.is_empty());
}

#[test]
fn oversized_foreground_popup_animates_fade_to_full_opacity() {
    let ctx = headless();
    ctx.set_zoom_factor(1.5);
    let mut app = App::new(Store::default(), None, None);
    app.store.settings.reduce_motion = false;

    let menu = ComposerMenu::Mention {
        range: 0..3,
        query: "src".into(),
        hits: (0..12).map(|i| format!("src/file_{i}.rs")).collect(),
        loading: false,
    };
    let anchor = egui::Rect::from_min_size(egui::pos2(16.0, 290.0), egui::vec2(440.0, 48.0));
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(540.0, 360.0));

    let run_popup = |app: &mut App, t: f64| {
        let raw = egui::RawInput {
            screen_rect: Some(viewport),
            time: Some(t),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = app.composer_menu_ui(ui.ctx(), anchor, &menu);
            app.animate_popups(ui.ctx());
        });
        out.textures_delta.clear();
    };

    run_popup(&mut app, 0.0);
    let rect = ctx
        .memory(|m| m.area_rect(ids::composer_menu()))
        .expect("composer_menu area_rect");
    assert!(
        rect.height() > viewport.height() * 0.8,
        "menu precisa exceder 80% da altura da janela para cobrir o cenário: rect={rect:?}, viewport={viewport:?}"
    );
    assert!(
        app.popup_seen.contains_key(&ids::composer_menu()),
        "popup acima de 80% da janela ainda deve entrar em popup_seen"
    );

    run_popup(&mut app, 0.05);
    let mid_fade = app.popup_layer_fade_id(&ctx, ids::composer_menu());
    assert!(
        mid_fade > 0.0 && mid_fade <= 1.0,
        "fade intermediário: {mid_fade}"
    );

    run_popup(&mut app, POPUP_ANIM_S + 0.1);
    assert_eq!(
        app.popup_layer_fade_id(&ctx, ids::composer_menu()),
        1.0,
        "popup não pode ficar preso em 0.0 de opacidade"
    );
}

#[test]
fn stop_with_empty_queue_clears_stale_queue_held_and_unblocks_resumir_and_steer() {
    // 1. Parar um turno com fila vazia deve limpar `queue_held` quando o processo sair.
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    app.stop(sid);
    assert!(app.queue_held.contains(&sid));
    tx.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    drop(tx);
    let t0 = Instant::now();
    while (app.busy(sid) || !app.closing.is_empty()) && t0.elapsed() < Duration::from_secs(5) {
        app.pump();
        app.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        !app.queue_held.contains(&sid),
        "queue_held obsoleto após saída com fila vazia deve ser limpo"
    );

    // 1b. Parar um turno com fila NÃO vazia deve manter `queue_held` após a saída.
    let (h2, tx2) = crate::slim::scripted_run();
    app.runs.insert(sid, h2);
    app.enqueue(sid, "pendente".into());
    app.stop(sid);
    tx2.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    drop(tx2);
    let t1 = Instant::now();
    while (app.busy(sid) || !app.closing.is_empty()) && t1.elapsed() < Duration::from_secs(5) {
        app.pump();
        app.send_queued();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        app.queue_held.contains(&sid),
        "fila não vazia parada pelo usuário deve continuar pausada"
    );
    assert_eq!(
        app.queued.get(&sid).map(Vec::as_slice),
        Some(["pendente".to_string()].as_slice())
    );

    // 2. Clicar em "Resumir" com `closing` ativo e `queue_held` marcado deve soltar `queue_held`
    //    para que `/compact` não fique travado em `send_queued`.
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app_r, _, sid_r) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app_r.store.session_mut(sid_r).unwrap();
        s.agent_session = Some("slim-resumir-held".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }
    app_r.closing.insert(
        sid_r,
        (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
    );
    app_r.queue_held.insert(sid_r);

    let _ = run_frame(&ctx, 0.0, |ui| app_r.context_notice(ui, sid_r));
    let out = run_frame(&ctx, 0.4, |ui| app_r.context_notice(ui, sid_r));
    let bounds = out
        .platform_output
        .accesskit_update
        .expect("accesskit")
        .nodes
        .into_iter()
        .find(|(_, node)| {
            node.label().is_some_and(|l| l.starts_with("Resumir"))
                && node.role() == egui::accesskit::Role::Button
        })
        .and_then(|(_, node)| node.bounds())
        .expect("botão Resumir");
    click_at(
        &ctx,
        egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        ),
        0.5,
        |ui| app_r.context_notice(ui, sid_r),
    );
    assert!(
        !app_r.queue_held.contains(&sid_r),
        "Resumir deve soltar queue_held ao enfileirar /compact"
    );
    assert_eq!(
        app_r.queued.get(&sid_r).map(Vec::as_slice),
        Some(["/compact".to_string()].as_slice())
    );
    if let Some((h, _)) = app_r.closing.remove(&sid_r) {
        h.stop();
    }

    // 3. `steer` com `@arquivo` enquanto `queue_held` está ativo deve soltar `queue_held`.
    let dir = crate::util::TestDir::new("steer-unholds-queue");
    std::fs::write(dir.path().join("nota.txt"), "conteudo").unwrap();
    let mut st = Store::default();
    let pid_s = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid_s = st.add_session(pid_s);
    let mut app_s = App::new(st, None, None);
    let (hs, _txs, _steers) = crate::slim::scripted_run_with_steers();
    app_s.runs.insert(sid_s, hs);
    app_s.queue_held.insert(sid_s);
    assert!(app_s.steer(sid_s, "leia @nota.txt".into()));
    assert!(!app_s.queue_held.contains(&sid_s));
    assert_eq!(
        app_s.queued.get(&sid_s).map(Vec::as_slice),
        Some(["leia @nota.txt".to_string()].as_slice())
    );
}

#[test]
fn project_menu_open_workspace_switches_to_empty_and_pinned_only_target_project() {
    let dir = crate::util::TestDir::new("project-menu-open-ws");
    let dir_a = dir.path().join("a");
    let dir_b = dir.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    st.settings.show_workspace = false;
    let pid_a = st.add_project("A", dir_a, AgentKind::Slim, Autonomy::Edit);
    let pid_b = st.add_project("B", dir_b, AgentKind::Slim, Autonomy::Edit);
    let sid_a = st.add_session(pid_a);
    let sid_b_archived = st.add_session(pid_b);
    if let Some(s) = st.session_mut(sid_b_archived) {
        s.archived = true;
    }
    st.selected_session = Some(sid_a);

    let ctx = headless();
    ctx.enable_accesskit();
    let mut app = App::new(st, None, None);
    let t = std::cell::Cell::new(0.0);
    let next_t = || {
        let v = t.get() + 0.05;
        t.set(v);
        v
    };

    let click_open_ws = |app: &mut App, proj: &Project| {
        let out = run_frame(&ctx, next_t(), |ui| app.project_menu(ui, proj));
        let bounds = out
            .platform_output
            .accesskit_update
            .expect("accesskit project_menu")
            .nodes
            .into_iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|l| l.contains("Abrir painel do projeto"))
                    && matches!(
                        node.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                    )
            })
            .and_then(|(_, node)| node.bounds())
            .expect("item Abrir painel do projeto");
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        click_at(&ctx, pos, next_t(), |ui| app.project_menu(ui, proj));
    };

    // Caso 1: projeto B sem sessões não arquivadas (apenas arquivada) abre o painel de B em rascunho.
    let proj_b = app.store.project(pid_b).unwrap().clone();
    app.ws.tab = Some(WsTab::Context);
    click_open_ws(&mut app, &proj_b);
    app.drawn.workspace = false;
    run_frame(&ctx, next_t(), |ui| app.frame(ui));
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.selected_project_id(), Some(pid_b));
    assert_eq!(app.ws.project, Some(pid_b));
    assert!(app.drawn.workspace);
    assert!(app.store.selected_session.is_none());

    // Caso 2: projeto B com apenas uma sessão fixada (não arquivada) seleciona essa sessão e abre B.
    let sid_b_pinned = app.store.add_session(pid_b);
    if let Some(s) = app.store.session_mut(sid_b_pinned) {
        s.pinned = true;
    }
    app.select_session(sid_a);
    app.switch_ws_project(pid_a);
    app.store.settings.show_workspace = false;
    run_frame(&ctx, next_t(), |ui| app.frame(ui));
    assert_eq!(app.ws.project, Some(pid_a));

    click_open_ws(&mut app, &proj_b);
    app.drawn.workspace = false;
    run_frame(&ctx, next_t(), |ui| app.frame(ui));
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.store.selected_session, Some(sid_b_pinned));
    assert_eq!(app.selected_project_id(), Some(pid_b));
    assert_eq!(app.ws.project, Some(pid_b));
    assert!(app.drawn.workspace);
}

#[test]
fn sidebar_rail_selects_pinned_session_when_project_has_only_pinned_sessions() {
    let dir = crate::util::TestDir::new("rail-pinned-only");
    let dir_a = dir.path().join("a");
    let dir_b = dir.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    st.settings.sidebar_collapsed = true;
    let pid_a = st.add_project("A", dir_a, AgentKind::Slim, Autonomy::Edit);
    let pid_b = st.add_project("B", dir_b, AgentKind::Slim, Autonomy::Edit);
    let sid_a = st.add_session(pid_a);
    let sid_b_archived = st.add_session(pid_b);
    if let Some(s) = st.session_mut(sid_b_archived) {
        s.archived = true;
    }
    let sid_b_pinned = st.add_session(pid_b);
    if let Some(s) = st.session_mut(sid_b_pinned) {
        s.pinned = true;
    }
    st.selected_session = Some(sid_a);

    let ctx = headless();
    ctx.enable_accesskit();
    let mut app = App::new(st, None, None);

    let out = run_frame(&ctx, 0.05, |ui| app.sidebar_rail(ui));
    let bounds = out
        .platform_output
        .accesskit_update
        .expect("accesskit sidebar_rail")
        .nodes
        .into_iter()
        .find(|(_, node)| {
            node.label() == Some("Projeto: B") && node.role() == egui::accesskit::Role::Button
        })
        .and_then(|(_, node)| node.bounds())
        .expect("botão Projeto: B");
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );
    click_at(&ctx, pos, 0.1, |ui| app.sidebar_rail(ui));

    assert_eq!(app.store.selected_session, Some(sid_b_pinned));
}

#[test]
fn markdown_copy_section_is_hidden_on_folded_and_streaming_partial_slices() {
    let ctx = headless();
    ctx.enable_accesskit();

    let find_btn = |out: &egui::FullOutput, label: &str| -> Option<egui::Pos2> {
        out.platform_output
            .accesskit_update
            .as_ref()?
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label() == Some(label)
                    && matches!(
                        n.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::Link
                    )
            })
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
    };

    // 1. Mensagem longa recolhida: não deve exibir "Copiar esta seção" no slice &blocks[..cut].
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.store.settings.reduce_motion = true;
    app.store.selected_session = Some(sid);

    let mut long_md = String::from("# Secao Principal\n\n");
    for k in 0..25 {
        long_md.push_str(&format!(
            "Paragrafo {k} com conteudo suficiente para passar do limite longo da resposta no teste.\n\n"
        ));
    }
    long_md.push_str("# Secao Final\n\nTexto final da secao.\n");
    app.store
        .session_mut(sid)
        .unwrap()
        .messages
        .push(Msg::Assistant { text: long_md });

    let mut t = 0.05;
    let out0 = run_frame(&ctx, t, |ui| app.transcript(ui, sid));
    let fold_pos = find_btn(&out0, "Recolher").expect("link Recolher");
    t += 0.05;
    click_at(&ctx, fold_pos, t, |ui| app.transcript(ui, sid));

    // Varre a região superior onde o título aparece (recolhido): nenhum ponto deve revelar "Copiar esta seção".
    for step in 0..14 {
        t += 0.03;
        let pos = egui::pos2(120.0, 20.0 + step as f32 * 16.0);
        let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
            app.transcript(ui, sid);
        });
        out.textures_delta.clear();
        assert!(
            find_btn(&out, "Copiar esta seção").is_none(),
            "não deve mostrar Copiar esta seção quando a resposta está recolhida (y={})",
            pos.y
        );
    }

    // Desrecolhe e confirma que na resposta inteira o botão aparece sobre o H1 e copia a seção completa.
    t += 0.05;
    let out1 = run_frame(&ctx, t, |ui| app.transcript(ui, sid));
    let unfold_pos =
        find_btn(&out1, "Mostrar a resposta inteira").expect("link Mostrar a resposta inteira");
    t += 0.05;
    click_at(&ctx, unfold_pos, t, |ui| app.transcript(ui, sid));

    let mut copy_pos = None;
    for step in 0..14 {
        t += 0.03;
        let pos = egui::pos2(120.0, 20.0 + step as f32 * 16.0);
        let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
            app.transcript(ui, sid);
        });
        out.textures_delta.clear();
        if let Some(p) = find_btn(&out, "Copiar esta seção") {
            copy_pos = Some(p);
            break;
        }
    }
    let copy_pos =
        copy_pos.expect("deve mostrar Copiar esta seção quando a resposta está completa");
    t += 0.05;
    let mut copied = String::new();
    for pressed in [true, false] {
        let ev = vec![
            egui::Event::PointerMoved(copy_pos),
            egui::Event::PointerButton {
                pos: copy_pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let mut out = ctx.run_ui(input(t, ev), |ui| app.transcript(ui, sid));
        out.textures_delta.clear();
        for cmd in out.platform_output.commands {
            if let egui::OutputCommand::CopyText(s) = cmd {
                copied = s;
            }
        }
    }
    assert!(copied.contains("# Secao Principal"));
    assert!(copied.contains("Paragrafo 24"));
    assert!(!copied.contains("# Secao Final"));

    // 2. Mensagem em streaming com state.stable_blocks (>1 bloco) e tail_blocks não vazio:
    // não deve exibir "Copiar esta seção" sobre o título dentro de stable_blocks.
    let (mut app_s, _, sid_s) = app_with(AgentKind::Slim, Autonomy::Edit);
    app_s.store.settings.reduce_motion = true;
    app_s.store.selected_session = Some(sid_s);
    let (h, _tx) = crate::slim::scripted_run();
    app_s.runs.insert(sid_s, h);
    app_s
        .store
        .session_mut(sid_s)
        .unwrap()
        .messages
        .push(Msg::Assistant {
            text:
                "# Secao Streaming\n\nParagrafo estavel antes do fim.\n\nParagrafo ainda chegando"
                    .into(),
        });

    for step in 0..10 {
        t += 0.03;
        let pos = egui::pos2(120.0, 16.0 + step as f32 * 16.0);
        let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
            app_s.transcript(ui, sid_s);
        });
        out.textures_delta.clear();
        assert!(
            find_btn(&out, "Copiar esta seção").is_none(),
            "não deve mostrar Copiar esta seção em stable_blocks durante streaming (y={})",
            pos.y
        );
    }
    assert!(
        app_s
            .tcache
            .stream_md
            .as_ref()
            .is_some_and(|s| s.stable_blocks.len() > 1),
        "pré-condição: stable_blocks precisa ter >1 bloco"
    );
}

#[test]
fn prop_r3_z1_2_sleep_gap_does_not_emit_false_silent_alert() {
    use crate::swarm::engine::{Host, SILENT_S, State};
    use crate::swarm::roster::{MemberSpec, Role, Workspace};
    use crate::watchdog::{PROMPT_S, SLEEP_GAP_S, Watch};

    // 1. Propriedade pura em `Watch::stall_compensated` e `Watch::tick`.
    crate::prop_harness::check(
        "prop_r3_z1_2_watch",
        128,
        |r| {
            let t0 = 1_000.0 + r.range(0, 50_000) as f64;
            let stall_before = r.range(0, 200) as f64 * 0.1; // 0.0 ..= 20.0s (< PROMPT_S)
            let is_sleep_gap = r.bool();
            let gap = if is_sleep_gap {
                SLEEP_GAP_S + 0.5 + r.range(0, 5_000) as f64
            } else {
                r.range(10, 99) as f64 * 0.1 // 1.0 ..= 9.9s (<= SLEEP_GAP_S)
            };
            (t0, stall_before, is_sleep_gap, gap)
        },
        |_| Vec::new(),
        |(t0, stall_before, is_sleep_gap, gap)| {
            let mut w = Watch::new(*t0);
            let tick1 = *t0 + *stall_before;
            if *stall_before >= 1.0 {
                w.tick(tick1, true);
            }
            let now = tick1 + *gap;
            let compensated = w.stall_compensated(now);
            let raw = w.stall(now);
            if *is_sleep_gap {
                if compensated > *stall_before + 1e-6 {
                    return Err(format!(
                        "sleep gap inflated stall_compensated={compensated} > stall_before={stall_before} (gap={gap})"
                    ));
                }
                if compensated >= PROMPT_S && *stall_before < PROMPT_S {
                    return Err(format!("sleep gap crossed PROMPT_S: {compensated}"));
                }
                let changed = w.tick(now, true);
                if changed || w.prompt_open() {
                    return Err("tick opened stall prompt after sleep gap".into());
                }
                if (w.stall(now) - compensated).abs() > 1e-6 {
                    return Err(format!(
                        "stall_compensated={compensated} diverged from post-tick stall={}",
                        w.stall(now)
                    ));
                }
            } else if (compensated - raw).abs() > 1e-6 {
                return Err(format!(
                    "non-sleep gap altered stall_compensated={compensated} vs raw={raw}"
                ));
            }
            Ok(())
        },
    );

    // 2. Propriedade integrada em `App::pump()` e `App::background` (`hidden_tick`).
    let ctx = headless();
    crate::prop_harness::check_no_shrink(
        "prop_r3_z1_2_app",
        16,
        |r| {
            let extra_s = 1.0 + r.range(0, 3_600) as f64;
            let focused = r.bool();
            let suffix = r.range(1, 9_999);
            (extra_s, focused, suffix)
        },
        |(extra_s, focused, suffix)| {
            let (mut app, coord_sid, dir) = mock_app(&format!("prop-sleep-{suffix}"));
            app.swarm.root = dir.join("swarms");
            assert!(
                app.swarm_on_send(coord_sid, "/swarm test sleep gap")
                    .is_some()
            );
            let swarm_id = app
                .store
                .session(coord_sid)
                .unwrap()
                .swarm
                .clone()
                .unwrap()
                .id;
            let worker_spec = MemberSpec {
                name: "worker".into(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: crate::swarm::mentions::COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Mock,
                workspace: Workspace::Same,
                readonly: false,
                with: String::new(),
                channels: Vec::new(),
            };
            let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None).unwrap();
            let (h, _tx) = crate::slim::scripted_run();
            app.runs.insert(worker_sid, h);
            let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
            let board = crate::swarm::board::Board::at(&eng.dir);
            board
                .append(crate::swarm::board::Entry::control(
                    crate::swarm::roster::APP,
                    crate::swarm::roster::Control::Add {
                        member: MemberSpec {
                            session_id: worker_sid,
                            ..worker_spec
                        },
                    },
                ))
                .unwrap();
            eng.poll(&mut app).unwrap();
            app.swarm.engines.insert(swarm_id.clone(), eng);

            let long_ago = app.now_s() - SILENT_S - *extra_s;

            // Chamada direta a `app.pump()` sem `tick_watch` prévio.
            app.watch.insert(worker_sid, Watch::new(long_ago));
            app.swarm.polled = None;
            app.pump();
            {
                let eng = &app.swarm.engines[&swarm_id];
                if eng.state("worker", &app) != State::Working
                    || eng.entries.iter().any(|e| e.text.contains("looks stuck"))
                {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err("pump() emitted false silent alert after sleep gap".into());
                }
            }

            // Ciclo completo `App::background` via `hidden_tick`.
            app.watch.insert(worker_sid, Watch::new(long_ago));
            app.swarm.polled = None;
            let _ = hidden_tick(&ctx, &mut app, *focused);
            {
                let eng = &app.swarm.engines[&swarm_id];
                if eng.state("worker", &app) != State::Working
                    || eng.entries.iter().any(|e| e.text.contains("looks stuck"))
                {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err("background() emitted false silent alert after sleep gap".into());
                }
            }
            if app.watch[&worker_sid].stall(app.now_s()) >= 1.0 {
                let _ = std::fs::remove_dir_all(&dir);
                return Err("tick_watch failed to compensate sleep gap".into());
            }
            let _ = std::fs::remove_dir_all(&dir);
            Ok(())
        },
    );
}

#[test]
fn prop_r3_z4_1_default_provider_ensures_accounts_status() {
    use slim_tui::api::LoginProvider;

    let ctx = headless();
    ctx.enable_accesskit();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r3_z4_1_ensure_status",
        32,
        |r| {
            let meta = r.pick(&crate::accounts::PROVIDERS);
            let autonomy = *r.pick(&[Autonomy::ReadOnly, Autonomy::Edit, Autonomy::Full]);
            let model = if r.bool() {
                String::new()
            } else {
                format!("model-{}", r.ident(6))
            };
            let effort = *r.pick(&["", "low", "medium", "high"]);
            let perm = r.permutation(5);
            let prompt = {
                let s = r.utf8_str(8);
                if s.trim().is_empty() { "oi".into() } else { s }
            };
            (
                meta.login,
                meta.store_key,
                autonomy,
                model,
                effort.to_string(),
                perm,
                prompt,
            )
        },
        |(prov, store_key, autonomy, model, effort, perm, prompt)| {
            let dir = crate::util::TestDir::new("prop-r3-z4-1");
            let mut st = Store::default();
            let pid = st.add_project("P", dir.path().to_path_buf(), AgentKind::Slim, *autonomy);
            if let Some(p) = st.project_mut(pid) {
                p.model = model.clone();
                p.effort = effort.clone();
            }
            let sid = st.add_session(pid);
            st.selected_session = Some(sid);
            let mut app = App::new(st, None, None);

            if !app.accounts.is_status_loaded() {
                return Err("App::new did not mark accounts status_loaded".into());
            }

            app.accounts.connected = [false; crate::accounts::PROVIDERS.len()];
            app.accounts.connected[crate::accounts::index(*prov)] = true;
            app.accounts.active = Some(*prov);

            let proj = app.store.project(pid).unwrap().clone();
            if !proj.provider.is_empty() {
                return Err("expected default empty provider on project".into());
            }

            app.accounts.offline = false;
            let pre = app
                .prewarm_request(sid)
                .ok_or_else(|| "prewarm_request returned None".to_string())?;
            if pre.provider != *store_key {
                return Err(format!(
                    "prewarm_request provider={} != {store_key}",
                    pre.provider
                ));
            }
            app.accounts.offline = true;

            for &op in perm {
                app.accounts.reset_status_loaded_for_test();
                if app.accounts.is_status_loaded() {
                    return Err("reset_status_loaded_for_test failed".into());
                }
                match op {
                    0 => {
                        let req = app
                            .run_request(sid, prompt.clone())
                            .ok_or_else(|| "run_request returned None".to_string())?;
                        if !app.accounts.is_status_loaded() {
                            return Err("run_request did not call ensure_status".into());
                        }
                        if req.provider != *store_key {
                            return Err(format!(
                                "run_request provider={} != {store_key}",
                                req.provider
                            ));
                        }
                    }
                    1 => {
                        let resolved = app.resolve_assist_provider(Some(pid));
                        if !app.accounts.is_status_loaded() {
                            return Err("resolve_assist_provider did not call ensure_status".into());
                        }
                        if resolved != Some(*prov) {
                            return Err(format!(
                                "resolve_assist_provider={resolved:?} != {prov:?}"
                            ));
                        }
                    }
                    2 => {
                        let target = app.resolve_turn_review_target(&proj, model);
                        if !app.accounts.is_status_loaded() {
                            return Err(
                                "resolve_turn_review_target did not call ensure_status".into()
                            );
                        }
                        if target.map(|(p, _)| p) != Some(*prov) {
                            return Err("resolve_turn_review_target missed active provider".into());
                        }
                    }
                    3 => {
                        app.edit_project(&proj);
                        if !app.accounts.is_status_loaded() {
                            return Err("edit_project did not call ensure_status".into());
                        }
                    }
                    4 => {
                        app.edit_project(&proj);
                        app.accounts.reset_status_loaded_for_test();
                        let _ = run_frame(&ctx, next_t(0.05), |ui| app.dialogs(ui.ctx()));
                        let out = run_frame(&ctx, next_t(0.4), |ui| app.dialogs(ui.ctx()));
                        if !app.accounts.is_status_loaded() {
                            return Err(
                                "Dialog::EditProject render did not call ensure_status".into()
                            );
                        }
                        let update = out
                            .platform_output
                            .accesskit_update
                            .ok_or_else(|| "missing accesskit update".to_string())?;
                        if !update.nodes.iter().any(|(_, n)| {
                            n.role() == egui::accesskit::Role::Button
                                && n.label().is_some_and(|l| l.starts_with("Escolher"))
                        }) {
                            return Err("EditProject dialog missing model picker button".into());
                        }
                    }
                    _ => unreachable!(),
                }
            }
            let _ = LoginProvider::OpenAiCodex;
            Ok(())
        },
    );
}

#[cfg(unix)]
#[test]
fn prop_r3_z4_2_symlinked_workspace_tree_matches_git_changes_and_rel_paths() {
    let ctx = headless();
    ctx.enable_accesskit();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };

    let git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out);
    };

    let seed = crate::util::SeedGitRepo::new("seed-r3-z4-2", &[]);
    let seq = std::cell::Cell::new(0usize);
    crate::prop_harness::check_no_shrink(
        "prop_r3_z4_2_symlink_tree",
        4,
        |r| {
            let idx = seq.get();
            seq.set(idx + 1);
            let depth = if idx < 3 { idx + 1 } else { r.range(1, 3) };
            let mut dirs = Vec::with_capacity(depth);
            for i in 0..depth {
                dirs.push(format!("d{i}_{}", r.ident(5)));
            }
            let mod_name = format!("mod_{}.rs", r.ident(5));
            let clean_name = format!("clean_{}.md", r.ident(5));
            let clean_root_name = format!("root_clean_{}.txt", r.ident(5));
            (dirs, mod_name, clean_name, clean_root_name)
        },
        |(dirs, mod_name, clean_name, clean_root_name)| {
            let base = crate::util::TestDir::new("prop-r3-z4-2");
            let target = base.path().join("target");
            let link = base.path().join("link");
            seed.clone_to(&target);
            let mut nested_rel = PathBuf::new();
            for d in dirs {
                nested_rel.push(d);
            }
            std::fs::create_dir_all(target.join(&nested_rel)).unwrap();
            let mod_rel = nested_rel.join(mod_name);
            let clean_rel = nested_rel.join(clean_name);
            std::fs::write(target.join(clean_root_name), "clean root\n").unwrap();
            std::fs::write(target.join(&clean_rel), "clean nested\n").unwrap();
            std::fs::write(target.join(&mod_rel), "fn main() {}\n").unwrap();

            git(&target, &["add", "-A"]);
            git(&target, &["commit", "-q", "-m", "init"]);
            std::fs::write(target.join(&mod_rel), "fn main() { let _ = 1; }\n").unwrap();

            std::os::unix::fs::symlink(&target, &link).unwrap();

            let mut st = Store::default();
            let pid = st.add_project("Symlinked", link.clone(), AgentKind::Slim, Autonomy::Edit);
            let _sid = st.add_session(pid);
            let mut app = App::new(st, None, None);

            let daemon = slim_core::project_index::for_workspace(&link).unwrap();
            app.ws.index.daemon = Some(daemon);

            let changes = workspace::git_status(&link).unwrap();
            let (changed, changed_dirs) = ws::changed_paths(&link, &changes);
            app.ws.changes.changed = changed;
            app.ws.changes.changed_dirs = changed_dirs;
            app.ws.tree.modified_only = true;

            let mut acc = link.clone();
            let mut expanded_dirs = Vec::new();
            for d in dirs {
                acc = acc.join(d);
                app.ws.tree.open_dirs.insert(acc.clone());
                expanded_dirs.push((d.clone(), acc.clone()));
            }

            let proj = app.store.project(pid).unwrap().clone();
            let out = run_frame(&ctx, next_t(0.05), |ui| {
                app.files_tab(ui, &proj);
            });

            // Verificar invariante de ancoragem uncanonical em todos os níveis expandidos.
            let mut parent = link.clone();
            for (d_name, dir_path) in &expanded_dirs {
                let entries = &app.ws.tree.dir_cache[&parent].0;
                for e in entries.iter() {
                    if e.path != parent.join(&e.name) {
                        return Err(format!(
                            "entry path {:?} not anchored to {:?}",
                            e.path, parent
                        ));
                    }
                }
                let dir_entry = entries
                    .iter()
                    .find(|e| &e.name == d_name)
                    .ok_or_else(|| format!("missing dir {d_name} in {parent:?}"))?;
                if !app.ws.changes.changed_dirs.contains(&dir_entry.path) {
                    return Err(format!("dir {:?} missing in changed_dirs", dir_entry.path));
                }
                parent = dir_path.clone();
            }

            let leaf_entries = &app.ws.tree.dir_cache[&parent].0;
            for e in leaf_entries.iter() {
                if e.path != parent.join(&e.name) {
                    return Err(format!(
                        "leaf entry {:?} not anchored to {:?}",
                        e.path, parent
                    ));
                }
            }
            let mod_entry = leaf_entries
                .iter()
                .find(|e| &e.name == mod_name)
                .ok_or_else(|| format!("missing {mod_name} in {parent:?}"))?;
            if !app.ws.changes.changed.contains_key(&mod_entry.path) {
                return Err(format!(
                    "{:?} missing from ws.changes.changed",
                    mod_entry.path
                ));
            }
            let expected_rel = mod_rel.to_string_lossy().replace('\\', "/");
            let got_rel = rel_to_workspace(&mod_entry.path, &link, &proj.path);
            if got_rel != expected_rel {
                return Err(format!("rel_to_workspace={got_rel:?} != {expected_rel:?}"));
            }

            let update = out
                .platform_output
                .accesskit_update
                .ok_or_else(|| "missing accesskit update".to_string())?;
            let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
            if !labels.iter().any(|l| l.contains(mod_name)) {
                return Err(format!("{mod_name} hidden under M filter: {labels:?}"));
            }
            if labels
                .iter()
                .any(|l| l.contains(clean_name) || l.contains(clean_root_name))
            {
                return Err(format!("clean file visible under M filter: {labels:?}"));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r3_z4_3_waiting_prompt_roundtrip_preserves_single_user_msg() {
    let ctx = headless();
    ctx.enable_accesskit();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r3_z4_3_waiting_roundtrip",
        24,
        |r| {
            let is_subagents = r.bool();
            let raw_body = format!("task-{}", r.ident(8));
            let prompt = if is_subagents {
                format!("/subagents {raw_body}")
            } else {
                raw_body.clone()
            };
            let extras = r.vec_of(0, 2, |rng| format!("extra-{}", rng.ident(7)));
            let release = r.bool();
            (is_subagents, raw_body, prompt, extras, release)
        },
        |(is_subagents, raw_body, prompt, extras, release)| {
            let dir = crate::util::TestDir::new("prop-r3-z4-3");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            let mut app = App::new(st, None, None);

            app.closing.insert(
                sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app.send(sid, prompt.clone());
            for ex in extras {
                app.enqueue(sid, ex.clone());
            }
            let expected_queued = app.queued.get(&sid).cloned().unwrap_or_default();

            if !app.waiting.contains_key(&sid) {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err("send while closing did not park in waiting".into());
            }
            if *is_subagents && !app.waiting[&sid].contains("[Diretiva /subagents]") {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err("subagents directive missing from waiting prompt".into());
            }

            app.sync_saved_queues();
            if let Some((h, _)) = app.closing.remove(&sid) {
                h.stop();
            }

            let json = serde_json::to_string(&app.store).unwrap();
            let saved: Store = serde_json::from_str(&json).unwrap();
            let legacy_json = json.replace("\"waiting\":", "\"legacy_ignored\":");
            let legacy: Store = serde_json::from_str(&legacy_json).unwrap();
            if legacy.session(sid).unwrap().waiting.is_some() {
                return Err("legacy JSON unexpectedly populated waiting".into());
            }

            let mut reopened = App::new(saved, None, None);
            if !reopened.waiting_held.contains_key(&sid) || !reopened.queue_held.contains(&sid) {
                return Err("reopen did not restore waiting_held + queue_held".into());
            }
            if reopened.busy(sid) {
                return Err("reopened session should not be busy before release".into());
            }
            if reopened.queued.get(&sid).cloned().unwrap_or_default() != expected_queued {
                return Err("waiting prompt leaked into Session::queued".into());
            }

            let chip = reopened
                .queue_chip(sid)
                .ok_or_else(|| "missing queue_chip".to_string())?;
            if !chip.text.contains("Na fila · pausada") || !chip.text.contains(prompt) {
                return Err(format!("unexpected chip text: {}", chip.text));
            }
            if chip.text.contains("[Diretiva /subagents]") {
                return Err(format!("chip leaked wrapped directive: {}", chip.text));
            }

            let _ = run_frame(&ctx, next_t(0.05), |ui| reopened.work_strip(ui, sid));
            let out = run_frame(&ctx, next_t(0.25), |ui| reopened.work_strip(ui, sid));
            let update = out
                .platform_output
                .accesskit_update
                .ok_or_else(|| "missing accesskit".to_string())?;
            let btn_labels: Vec<&str> = update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
                .filter_map(|(_, n)| n.label())
                .collect();
            if !btn_labels.iter().any(|l| l.starts_with("Enviar"))
                || !btn_labels.iter().any(|l| l.starts_with("Cancelar"))
                || btn_labels.iter().any(|l| l.starts_with("Editar"))
            {
                return Err(format!(
                    "unexpected waiting_held work_strip buttons: {btn_labels:?}"
                ));
            }

            if *release {
                reopened.queue_held.remove(&sid);
                reopened.send_queued();
                let t0 = Instant::now();
                while (reopened.busy(sid)
                    || !reopened.closing.is_empty()
                    || reopened.waiting_held.contains_key(&sid)
                    || reopened.queued.contains_key(&sid))
                    && t0.elapsed() < Duration::from_secs(10)
                {
                    reopened.pump();
                    reopened.send_queued();
                    std::thread::sleep(Duration::from_millis(2));
                }

                let msgs = &reopened.store.session(sid).unwrap().messages;
                let user_msgs: Vec<&str> = msgs
                    .iter()
                    .filter_map(|m| match m {
                        Msg::User { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let mut expected_users = vec![prompt.as_str()];
                expected_users.extend(expected_queued.iter().map(String::as_str));
                if user_msgs != expected_users {
                    return Err(format!(
                        "user_msgs={user_msgs:?} != expected={expected_users:?}"
                    ));
                }
                let expected_first_reply = format!("Recebi: {raw_body}");
                let replies: Vec<&str> = msgs
                    .iter()
                    .filter_map(|m| match m {
                        Msg::Assistant { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                if replies
                    .iter()
                    .filter(|r| **r == expected_first_reply)
                    .count()
                    != 1
                {
                    return Err(format!("first reply count != 1: {replies:?}"));
                }
                if replies.iter().filter(|r| r.contains("Recebi:")).count() != expected_users.len()
                {
                    return Err(format!("reply count mismatch: {replies:?}"));
                }
            } else {
                let cancel_pos = update
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.role() == egui::accesskit::Role::Button
                            && n.label().is_some_and(|l| l.starts_with("Cancelar"))
                    })
                    .and_then(|(_, n)| n.bounds())
                    .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
                    .ok_or_else(|| "missing Cancelar bounds".to_string())?;
                click_at(&ctx, cancel_pos, next_t(0.1), |ui| {
                    reopened.work_strip(ui, sid)
                });
                if reopened.waiting_held.contains_key(&sid)
                    || reopened.queue_held.contains(&sid)
                    || !reopened.composer.is_empty()
                {
                    return Err("Cancelar did not clean waiting_held/queue_held cleanly".into());
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r4_z4_1_submit_and_review_blocked_while_waiting_held() {
    let ctx = headless();
    ctx.enable_accesskit();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r4_z4_1_waiting_held_blocks",
        20,
        |r| {
            let first = format!("primeira-{}", r.ident(6));
            let draft = format!("segunda-{}", r.ident(6));
            let comment = format!("revisao-{}", r.ident(6));
            let actions = r.vec_of(2, 5, |rng| rng.bool());
            (first, draft, comment, actions)
        },
        |(first, draft, comment, actions)| {
            let dir = crate::util::TestDir::new("prop-r4-z4-1");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            let mut app = App::new(st, None, None);

            app.closing.insert(
                sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app.send(sid, first.clone());
            app.sync_saved_queues();
            if let Some((h, _)) = app.closing.remove(&sid) {
                h.stop();
            }

            let saved: Store =
                serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
            let mut reopened = App::new(saved, None, None);
            reopened.store.selected_session = Some(sid);
            reopened.composer = draft.clone();

            let diff_lines = vec![steps::diff_line(workspace::DiffKind::Add, "let x = 1;")];
            let rctx = review::DiffReviewCtx {
                sid,
                scope: review::CHANGES_STAGED,
                file: "src/lib.rs",
                lines: &diff_lines,
            };
            reopened.review.click_line(&rctx, 0, false);
            reopened.review.editor.as_mut().unwrap().draft = comment.clone();
            if !reopened.review.save_editor(&diff_lines) {
                return Err("failed to save review comment".into());
            }

            for &do_composer in actions {
                reopened.toasts.clear();
                if do_composer {
                    reopened.submit_composer();
                } else {
                    let pos = {
                        let out =
                            run_frame(&ctx, next_t(0.05), |ui| reopened.review_strip(ui, sid));
                        let update = out
                            .platform_output
                            .accesskit_update
                            .ok_or_else(|| "missing review accesskit".to_string())?;
                        let b = update
                            .nodes
                            .iter()
                            .find(|(_, n)| {
                                n.role() == egui::accesskit::Role::Button
                                    && n.label().is_some_and(|l| l.starts_with("Enviar revisão"))
                            })
                            .and_then(|(_, n)| n.bounds())
                            .ok_or_else(|| "missing Enviar revisão button".to_string())?;
                        egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
                    };
                    click_at(&ctx, pos, next_t(0.05), |ui| reopened.review_strip(ui, sid));
                }
                reopened.pump();
                reopened.send_queued();

                if reopened.composer != *draft {
                    return Err("submit_composer cleared draft while waiting_held active".into());
                }
                if !reopened
                    .review
                    .has_inline_widgets(sid, review::CHANGES_STAGED, "src/lib.rs")
                {
                    return Err("review comment cleared while waiting_held active".into());
                }
                if reopened.waiting_held.get(&sid).map(String::as_str) != Some(first.as_str())
                    || !reopened.queue_held.contains(&sid)
                    || reopened.busy(sid)
                {
                    return Err("waiting_held/queue_held bypassed before resolution".into());
                }
                if !reopened
                    .toasts
                    .iter()
                    .any(|t| t.msg.contains("fila pausada"))
                {
                    return Err("missing fila pausada toast".into());
                }
            }

            // Resolver "Enviar" na faixa da fila executa `first` primeiro, e só depois `draft`.
            let _ = run_frame(&ctx, next_t(0.05), |ui| reopened.work_strip(ui, sid));
            let release_pos = {
                let out = run_frame(&ctx, next_t(0.3), |ui| reopened.work_strip(ui, sid));
                let update = out.platform_output.accesskit_update.expect("accesskit");
                let b = update
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.role() == egui::accesskit::Role::Button
                            && n.label().is_some_and(|l| l == "Enviar")
                    })
                    .and_then(|(_, n)| n.bounds())
                    .ok_or_else(|| "missing Enviar button in work_strip".to_string())?;
                egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
            };
            click_at(&ctx, release_pos, next_t(0.05), |ui| {
                reopened.work_strip(ui, sid)
            });
            reopened.send_queued();
            let t0 = Instant::now();
            while (reopened.busy(sid) || !reopened.closing.is_empty())
                && t0.elapsed() < Duration::from_secs(10)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }

            reopened.submit_composer();
            let t1 = Instant::now();
            while (reopened.busy(sid) || !reopened.closing.is_empty())
                && t1.elapsed() < Duration::from_secs(10)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }

            let msgs = &reopened.store.session(sid).unwrap().messages;
            let mut turns: Vec<(&str, Vec<&str>)> = Vec::new();
            for m in msgs {
                match m {
                    Msg::User { text, .. } => turns.push((text.as_str(), Vec::new())),
                    Msg::Assistant { text } => {
                        if let Some(last) = turns.last_mut() {
                            last.1.push(text.as_str());
                        }
                    }
                    _ => {}
                }
            }
            if turns.len() != 2
                || turns[0].0 != first
                || !turns[0].1.iter().any(|t| *t == format!("Recebi: {first}"))
                || turns[1].0 != draft
                || !turns[1].1.iter().any(|t| *t == format!("Recebi: {draft}"))
            {
                return Err(format!("turn ordering broken: {turns:?}"));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r5_z4_2_non_composer_triggers_blocked_by_waiting_held() {
    let ctx = headless();
    ctx.enable_accesskit();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r5_z4_2_non_composer_guard",
        20,
        |r| {
            let first = format!("primeira-{}", r.ident(6));
            let retry_msg = format!("retry-{}", r.ident(6));
            let compact_args = r.ascii_str(8);
            let perm = r.permutation(5);
            (first, retry_msg, compact_args, perm)
        },
        |(first, retry_msg, compact_args, perm)| {
            let dir = crate::util::TestDir::new("prop-r5-z4-2");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            {
                let s = st.session_mut(sid).unwrap();
                s.messages = vec![
                    Msg::User {
                        text: "anterior".into(),
                        at_ms: 1,
                        model: String::new(),
                    },
                    Msg::Tool {
                        id: "t1".into(),
                        name: "Bash".into(),
                        input: r#"{"command":"false"}"#.into(),
                        output: Some("boom".into()),
                        is_error: true,
                        started_ms: 1,
                        ended_ms: 2,
                    },
                    Msg::Assistant {
                        text: "falhou".into(),
                    },
                    Msg::Status {
                        text: "Erro ao executar".into(),
                        is_error: true,
                        at_ms: 3,
                    },
                ];
            }
            let mut app = App::new(st, None, None);
            app.closing.insert(
                sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app.send(sid, first.clone());
            app.sync_saved_queues();
            if let Some((h, _)) = app.closing.remove(&sid) {
                h.stop();
            }

            let saved: Store =
                serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
            let mut reopened = App::new(saved, None, None);
            reopened.store.selected_session = Some(sid);
            let msg_count_before = reopened.store.session(sid).unwrap().messages.len();

            for &op in perm {
                match op {
                    0 => {
                        reopened.toasts.clear();
                        reopened.send(sid, retry_msg.clone());
                        if !reopened
                            .toasts
                            .iter()
                            .any(|t| t.msg.contains("fila pausada"))
                        {
                            return Err("send() did not emit fila pausada toast".into());
                        }
                    }
                    1 => {
                        if reopened.compact(sid, "/compact".into(), compact_args.clone()) {
                            return Err("compact() bypassed waiting_held".into());
                        }
                    }
                    2 => {
                        let out_tr =
                            run_frame(&ctx, next_t(0.1), |ui| reopened.transcript(ui, sid));
                        let nodes = out_tr
                            .platform_output
                            .accesskit_update
                            .ok_or_else(|| "missing transcript accesskit".to_string())?
                            .nodes;
                        if nodes.iter().any(|(_, n)| {
                            n.role() == egui::accesskit::Role::Button
                                && matches!(
                                    n.label(),
                                    Some("Tentar de novo") | Some("Pedir para corrigir")
                                )
                        }) {
                            return Err(
                                "transcript exposed Retry/Pedir para corrigir with waiting_held"
                                    .into(),
                            );
                        }
                    }
                    3 => {
                        let out_ctx = run_frame(&ctx, next_t(0.1), |ui| reopened.context_tab(ui));
                        let compact_pos = out_ctx
                            .platform_output
                            .accesskit_update
                            .ok_or_else(|| "missing context_tab accesskit".to_string())?
                            .nodes
                            .into_iter()
                            .find(|(_, n)| {
                                n.role() == egui::accesskit::Role::Button
                                    && n.label() == Some("Compactar conversa (/compact)")
                            })
                            .and_then(|(_, n)| n.bounds())
                            .map(|b| {
                                egui::pos2(
                                    ((b.x0 + b.x1) * 0.5) as f32,
                                    ((b.y0 + b.y1) * 0.5) as f32,
                                )
                            })
                            .ok_or_else(|| "missing Compactar conversa button".to_string())?;
                        click_at(&ctx, compact_pos, next_t(0.1), |ui| {
                            reopened.context_tab(ui)
                        });
                    }
                    4 => {
                        let (mut slim_app, _, slim_sid) = app_with(AgentKind::Slim, Autonomy::Edit);
                        {
                            let s = slim_app.store.session_mut(slim_sid).unwrap();
                            s.agent_session = Some("slim-live-1".into());
                            s.agent_session_kind = Some(AgentKind::Slim);
                            s.context = (170_000, 200_000);
                        }
                        slim_app.waiting_held.insert(slim_sid, first.clone());
                        slim_app.queue_held.insert(slim_sid);
                        let _ = run_frame(&ctx, next_t(0.1), |ui| {
                            slim_app.context_notice(ui, slim_sid)
                        });
                        let out_notice = run_frame(&ctx, next_t(0.5), |ui| {
                            slim_app.context_notice(ui, slim_sid)
                        });
                        let notice_nodes = out_notice
                            .platform_output
                            .accesskit_update
                            .ok_or_else(|| "missing context_notice accesskit".to_string())?
                            .nodes;
                        if notice_nodes.iter().any(|(_, n)| {
                            n.role() == egui::accesskit::Role::Button
                                && n.label() == Some("Resumir")
                        }) {
                            return Err("context_notice exposed Resumir with waiting_held".into());
                        }
                    }
                    _ => unreachable!(),
                }

                if reopened.waiting_held.get(&sid).map(String::as_str) != Some(first.as_str())
                    || !reopened.queue_held.contains(&sid)
                    || reopened.busy(sid)
                    || reopened.store.session(sid).unwrap().messages.len() != msg_count_before
                {
                    return Err(format!("non-composer trigger {op} bypassed waiting_held"));
                }
            }

            reopened.queue_held.remove(&sid);
            reopened.send_queued();
            let t0 = Instant::now();
            while (reopened.busy(sid) || !reopened.closing.is_empty())
                && t0.elapsed() < Duration::from_secs(10)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            let msgs = &reopened.store.session(sid).unwrap().messages;
            let expected = format!("Recebi: {first}");
            if !msgs
                .iter()
                .any(|m| matches!(m, Msg::Assistant { text } if *text == expected))
            {
                return Err(format!("first prompt did not run after release: {msgs:?}"));
            }
            if msgs
                .iter()
                .filter(|m| matches!(m, Msg::User { .. }))
                .count()
                != 2
            {
                return Err(format!(
                    "unexpected Msg::User count after release: {msgs:?}"
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r5_z4_3_stop_in_waiting_parks_non_swarm_prompt() {
    crate::prop_harness::check_no_shrink(
        "prop_r5_z4_3_stop_waiting",
        24,
        |r| {
            let use_subagents = r.bool();
            let body = format!("body-{}", r.ident(8));
            let first = if use_subagents {
                format!("/subagents {body}")
            } else {
                body.clone()
            };
            let queued = r.vec_of(0, 3, |rng| format!("queued-{}", rng.ident(7)));
            (body, first, queued)
        },
        |(body, first, queued)| {
            let dir = crate::util::TestDir::new("prop-r5-z4-3");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            st.selected_session = Some(sid);
            let mut app = App::new(st, None, None);

            app.closing.insert(
                sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app.composer = first.clone();
            app.submit_composer();
            if !app.waiting.contains_key(&sid) || !app.busy(sid) {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err("submit_composer while closing did not enter waiting".into());
            }
            for q in queued {
                app.enqueue(sid, q.clone());
            }
            let expected_queued = app.queued.get(&sid).cloned().unwrap_or_default();

            app.stop(sid);
            if app.waiting.contains_key(&sid)
                || app.busy(sid)
                || !app.queue_held.contains(&sid)
                || !app.waiting_held.contains_key(&sid)
            {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err("App::stop did not park waiting prompt in waiting_held".into());
            }
            if app.waiting_held_labels.get(&sid).map(String::as_str) != Some(first.as_str()) {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err("waiting_held_labels did not preserve raw Msg::User text".into());
            }
            let chip = app
                .queue_chip(sid)
                .ok_or_else(|| "missing queue_chip after stop".to_string())?;
            if !chip.text.contains("Na fila · pausada") || !chip.text.contains(first) {
                if let Some((h, _)) = app.closing.remove(&sid) {
                    h.stop();
                }
                return Err(format!("unexpected queue_chip text: {}", chip.text));
            }

            if let Some((h, _)) = app.closing.remove(&sid) {
                h.stop();
            }
            app.queue_held.remove(&sid);
            app.send_queued();
            let t0 = Instant::now();
            while (app.busy(sid)
                || !app.closing.is_empty()
                || app.waiting_held.contains_key(&sid)
                || app.queued.contains_key(&sid))
                && t0.elapsed() < Duration::from_secs(10)
            {
                app.pump();
                app.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }

            let msgs = &app.store.session(sid).unwrap().messages;
            let user_texts: Vec<&str> = msgs
                .iter()
                .filter_map(|m| match m {
                    Msg::User { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            let mut expected_users = vec![first.as_str()];
            expected_users.extend(expected_queued.iter().map(String::as_str));
            if user_texts != expected_users {
                return Err(format!("user_texts={user_texts:?} != {expected_users:?}"));
            }
            let first_reply = format!("Recebi: {body}");
            if !msgs
                .iter()
                .any(|m| matches!(m, Msg::Assistant { text } if *text == first_reply))
            {
                return Err(format!("missing reply for first prompt: {msgs:?}"));
            }
            for q in &expected_queued {
                let first_line = q.lines().next().unwrap_or("");
                let expected_q = format!("Recebi: {first_line}");
                if !msgs
                    .iter()
                    .any(|m| matches!(m, Msg::Assistant { text } if *text == expected_q))
                {
                    return Err(format!("missing reply for queued {q}: {msgs:?}"));
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r6_z4_1_ws_dir_and_changes_sync_across_worktrees() {
    let ctx = headless();

    // 1. Propriedade pura: `reset_ws_for_lane_switch(sid)` limpa cache e cancela `rx` somente quando `sid` está selecionada.
    crate::prop_harness::check_no_shrink(
        "prop_r6_z4_1_reset_ws",
        16,
        |r| {
            let selected_matches = r.bool();
            let show_workspace = r.bool();
            let paths = r.vec_of(1, 4, |rng| rng.rel_path(2));
            (selected_matches, show_workspace, paths)
        },
        |(selected_matches, show_workspace, paths)| {
            let mut st = Store::default();
            st.settings.show_workspace = *show_workspace;
            let pid = st.add_project(
                "App",
                PathBuf::from("/tmp/proj"),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            let other = st.add_session(pid);
            st.selected_session = Some(if *selected_matches { sid } else { other });
            let mut app = App::new(st, None, None);

            app.ws.project = Some(pid);
            app.ws.dir = Some(PathBuf::from("/tmp/proj"));
            app.ws.changes.loaded = true;
            app.ws.changes.at = Some(Instant::now());
            app.ws.changes.changes = Some(std::rc::Rc::new(Vec::new()));
            for p in paths {
                app.ws
                    .changes
                    .changed
                    .insert(PathBuf::from("/tmp/proj").join(p), "M".into());
            }
            app.ws
                .changes
                .changed_dirs
                .insert(PathBuf::from("/tmp/proj/src"));
            app.ws.changes.rx.spawn(&ctx, || Some(Vec::new()));

            app.clear_lane_session(sid);
            if *selected_matches {
                if app.ws.changes.loaded
                    || app.ws.changes.at.is_some()
                    || app.ws.changes.changes.is_some()
                    || !app.ws.changes.changed.is_empty()
                    || !app.ws.changes.changed_dirs.is_empty()
                    || app.ws.changes.rx.is_busy()
                {
                    return Err(
                        "reset_ws_for_lane_switch left stale ws.changes on selected session".into(),
                    );
                }
            } else if !app.ws.changes.loaded || app.ws.changes.changed.is_empty() {
                return Err(
                    "reset_ws_for_lane_switch clobbered unselected session ws.changes".into(),
                );
            }
            Ok(())
        },
    );

    // 2. Propriedade com worktrees reais e painel fechado: `turn_file_marks` + `poll_changes` sincronizam `ws.dir`.
    let git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {:?}", out);
    };

    let time = std::cell::Cell::new(0.0_f64);
    let next_t = |dt: f64| {
        let v = time.get() + dt;
        time.set(v);
        v
    };
    let seed = crate::util::SeedGitRepo::new("seed-r6-z4-1", &[]);
    let seq = std::cell::Cell::new(0usize);
    crate::prop_harness::check_no_shrink(
        "prop_r6_z4_1_worktree_sync",
        4,
        |r| {
            let idx = seq.get();
            seq.set(idx + 1);
            let (mod_a, mod_b) = if idx < 4 {
                ((idx & 1) != 0, (idx & 2) != 0)
            } else {
                (r.bool(), r.bool())
            };
            let fname = format!("src/{}.rs", r.ident(6));
            let switches = r.vec_of(2, 4, |rng| rng.bool());
            (mod_a, mod_b, fname, switches)
        },
        |(mod_a, mod_b, fname, switches)| {
            let dir = crate::util::TestDir::new("prop-r6-z4-1");
            let proj_dir = dir.path().join("proj");
            let wt_dir = dir.path().join("lanes/s-2");
            seed.clone_to(&proj_dir);
            std::fs::create_dir_all(proj_dir.join("src")).unwrap();
            std::fs::write(proj_dir.join(fname), "pub fn a() {}\n").unwrap();
            git(&proj_dir, &["add", "-A"]);
            git(&proj_dir, &["commit", "-q", "-m", "seed"]);

            let work = crate::swarm::worktree::create(
                &proj_dir,
                &wt_dir,
                "slim/s-2",
                crate::swarm::roster::Workspace::Copy,
            )
            .map_err(|e| format!("worktree create: {e}"))?;

            if *mod_a {
                std::fs::write(proj_dir.join(fname), "pub fn a() { let _ = 1; }\n").unwrap();
            }
            if *mod_b {
                std::fs::write(wt_dir.join(fname), "pub fn a() { let _ = 2; }\n").unwrap();
            }

            let mut st = Store::default();
            st.settings.reduce_motion = true;
            st.settings.show_workspace = false;
            let pid = st.add_project("P", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
            let sid_a = st.add_session(pid);
            let sid_b = st.add_session(pid);
            if let Some(s) = st.session_mut(sid_b) {
                s.cwd = Some(work.cwd.clone());
                s.work = Some(work);
            }
            st.selected_session = Some(sid_a);

            let mut app = App::new(st, None, None);
            let files = [TurnFile {
                path: fname.clone(),
                added: 1,
                removed: 0,
                counted: true,
            }];
            for &use_b in switches {
                let (sid, expected_dir, expected_mod) = if use_b {
                    (sid_b, &wt_dir, *mod_b)
                } else {
                    (sid_a, &proj_dir, *mod_a)
                };
                let other_dir = if use_b { &proj_dir } else { &wt_dir };
                app.select_session(sid);

                let deadline = Instant::now() + Duration::from_secs(5);
                let mut marks = Vec::new();
                loop {
                    let mut out = ctx.run_ui(input(next_t(0.05), Vec::new()), |ui| {
                        marks = app.turn_file_marks(ui.ctx(), sid, &files);
                    });
                    out.textures_delta.clear();
                    if app.ws.dir.as_deref() == Some(expected_dir.as_path())
                        && app.ws.changes.loaded
                    {
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(format!("timeout syncing ws.dir to {expected_dir:?}"));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if app.ws.changes.changed.contains_key(&other_dir.join(fname)) {
                    return Err("ws.changes.changed retained key from other worktree".into());
                }
                let got_mark = marks.first().is_some_and(Option::is_some);
                if got_mark != expected_mod {
                    return Err(format!(
                        "turn_file_marks mismatch for use_b={use_b}: got={got_mark} expected={expected_mod}"
                    ));
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r6_z4_2_ws_shortcuts_switch_project_before_mutating_ws() {
    let ctx = headless();
    let all_tabs = [
        WsTab::Files,
        WsTab::Changes,
        WsTab::Terminal,
        WsTab::Subagents,
        WsTab::Context,
    ];

    crate::prop_harness::check_no_shrink(
        "prop_r6_z4_2_ws_shortcuts",
        8,
        |r| {
            let n_proj = r.range(2, 4);
            let init_tabs: Vec<WsTab> = (0..n_proj).map(|_| *r.pick(&all_tabs)).collect();
            let ops = r.vec_of(3, 5, |rng| {
                let from_idx = rng.usize(n_proj);
                let to_idx = (from_idx + 1 + rng.usize(n_proj - 1)) % n_proj;
                let action = rng.usize(9);
                (from_idx, to_idx, action)
            });
            (n_proj, init_tabs, ops)
        },
        |(n_proj, init_tabs, ops)| {
            let dir = crate::util::TestDir::new("prop-r6-z4-2");
            let mut st = Store::default();
            st.settings.reduce_motion = true;
            st.settings.show_workspace = true;
            let mut pids = Vec::new();
            let mut sids = Vec::new();
            for i in 0..*n_proj {
                let pdir = dir.path().join(format!("p{i}"));
                std::fs::create_dir_all(&pdir).unwrap();
                let pid = st.add_project(&format!("P{i}"), pdir, AgentKind::Slim, Autonomy::Edit);
                let sid = st.add_session(pid);
                pids.push(pid);
                sids.push(sid);
            }
            st.selected_session = Some(sids[0]);

            let mut app = App::new(st, None, None);
            let t = std::cell::Cell::new(0.0);
            let next_t = || {
                let v = t.get() + 0.05;
                t.set(v);
                v
            };
            let step = |app: &mut App, events: Vec<egui::Event>| {
                let mut out = ctx.run_ui(input(next_t(), events), |ui| app.frame(ui));
                out.textures_delta.clear();
            };
            let key = |k: Key, modifiers: egui::Modifiers| egui::Event::Key {
                key: k,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };

            let mut expected_saved: Vec<WsTab> = init_tabs.clone();
            for i in 0..*n_proj {
                app.select_session(sids[i]);
                step(&mut app, Vec::new());
                app.ws.tab = Some(expected_saved[i]);
                step(&mut app, Vec::new());
            }

            for &(from_idx, to_idx, action) in ops {
                // Garante painel fechado em `from_idx` antes de trocar sessão para `to_idx`.
                app.select_session(sids[from_idx]);
                app.store.settings.show_workspace = true;
                step(&mut app, Vec::new());
                app.ws.tab = Some(expected_saved[from_idx]);
                app.ws.focus_term = false;
                app.ws.tree.focus_filter = false;
                step(&mut app, Vec::new());
                app.store.settings.show_workspace = false;
                step(&mut app, Vec::new());
                app.select_session(sids[to_idx]);
                step(&mut app, Vec::new());

                let (expected_tab, expected_focus_term, expected_focus_filter) = match action {
                    0 => {
                        let mut out = ctx.run_ui(
                            input(next_t(), vec![key(Key::J, egui::Modifiers::COMMAND)]),
                            |ui| app.shortcuts(ui.ctx()),
                        );
                        out.textures_delta.clear();
                        (WsTab::Terminal, true, false)
                    }
                    1 => {
                        let mut out = ctx.run_ui(
                            input(
                                next_t(),
                                vec![key(
                                    Key::O,
                                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                                )],
                            ),
                            |ui| app.shortcuts(ui.ctx()),
                        );
                        out.textures_delta.clear();
                        (WsTab::Files, false, true)
                    }
                    2..=6 => {
                        let (k, tab) = match action {
                            2 => (Key::Num1, WsTab::Files),
                            3 => (Key::Num2, WsTab::Changes),
                            4 => (Key::Num3, WsTab::Terminal),
                            5 => (Key::Num4, WsTab::Subagents),
                            _ => (Key::Num5, WsTab::Context),
                        };
                        step(
                            &mut app,
                            vec![key(k, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT)],
                        );
                        (tab, false, false)
                    }
                    7 => {
                        step(&mut app, vec![key(Key::P, egui::Modifiers::COMMAND)]);
                        step(&mut app, vec![egui::Event::Text("Painel: Terminal".into())]);
                        step(&mut app, vec![key(Key::Enter, egui::Modifiers::NONE)]);
                        (WsTab::Terminal, false, false)
                    }
                    _ => {
                        let tab = all_tabs[action % all_tabs.len()];
                        app.open_ws_tab(Some(pids[to_idx]), tab);
                        (tab, false, false)
                    }
                };

                expected_saved[to_idx] = expected_tab;
                if !app.store.settings.show_workspace
                    || app.ws.project != Some(pids[to_idx])
                    || app.ws.tab != Some(expected_tab)
                {
                    return Err(format!(
                        "action {action} wrong ws state: open={} proj={:?} (exp {:?}) tab={:?} (exp {:?})",
                        app.store.settings.show_workspace,
                        app.ws.project,
                        Some(pids[to_idx]),
                        app.ws.tab,
                        Some(expected_tab)
                    ));
                }
                if expected_focus_term && !app.ws.focus_term {
                    return Err("Cmd+J lost focus_term".into());
                }
                if expected_focus_filter && !app.ws.tree.focus_filter {
                    return Err("Cmd+Shift+O lost focus_filter".into());
                }

                for i in 0..*n_proj {
                    if i == to_idx {
                        continue;
                    }
                    let saved = app.ws_saved.get(&pids[i]);
                    if saved.and_then(|w| w.tab) != Some(expected_saved[i]) {
                        return Err(format!(
                            "corrupted saved tab for project {i}: got {:?} != {:?}",
                            saved.and_then(|w| w.tab),
                            Some(expected_saved[i])
                        ));
                    }
                    if i == from_idx && saved.is_some_and(|w| w.focus_term || w.tree.focus_filter) {
                        return Err(format!(
                            "leaked focus flags into saved state for from-project {i}"
                        ));
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r10_z4_1_swarm_wake_cannot_bypass_queue_held_with_queued() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::cursors;
    use crate::swarm::engine::Host;
    use crate::swarm::mentions::{COORDINATOR, Mention, Via};
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    crate::prop_harness::check_no_shrink(
        "prop_r10_z4_1_swarm_queue_held",
        20,
        |r| {
            let via_stop = r.bool();
            let queued_msgs = r.vec_of(1, 3, |rng| format!("fila-{}", rng.ident(6)));
            let mention_msg = format!("@worker siga-{}", r.ident(6));
            let direct_host = format!("host-{}", r.ident(6));
            let direct_swarm = format!("swarm-{}", r.ident(6));
            let call_perm = r.permutation(3);
            (
                via_stop,
                queued_msgs,
                mention_msg,
                direct_host,
                direct_swarm,
                call_perm,
            )
        },
        |(via_stop, queued_msgs, mention_msg, direct_host, direct_swarm, call_perm)| {
            let dir = crate::util::TestDir::new("prop-r10-z4-1");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let coord_sid = st.add_session(pid);
            let mut app = App::new(st, None, None);
            app.swarm.root = dir.path().join("swarms");

            if app.swarm_on_send(coord_sid, "/swarm test").is_none() {
                return Err("swarm_on_send failed for coordinator".into());
            }
            let swarm_id = app
                .store
                .session(coord_sid)
                .unwrap()
                .swarm
                .clone()
                .unwrap()
                .id;
            let worker_spec = MemberSpec {
                name: "worker".into(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Mock,
                workspace: Workspace::Same,
                readonly: false,
                with: String::new(),
                channels: Vec::new(),
            };
            let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None)
                .map_err(|e| format!("create_session: {e}"))?;
            let eng_dir = {
                let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
                Board::at(&eng.dir)
                    .append(Entry::control(
                        APP,
                        Control::Add {
                            member: MemberSpec {
                                session_id: worker_sid,
                                ..worker_spec
                            },
                        },
                    ))
                    .unwrap();
                eng.poll(&mut app).unwrap();
                let d = eng.dir.clone();
                app.swarm.engines.insert(swarm_id.clone(), eng);
                d
            };

            for q in queued_msgs {
                app.enqueue(worker_sid, q.clone());
            }
            let expected_queued = app.queued.get(&worker_sid).cloned().unwrap_or_default();
            let mut active_app = if *via_stop {
                let (h, tx) = crate::slim::scripted_run();
                app.runs.insert(worker_sid, h);
                app.stop(worker_sid);
                tx.send(AgentEvent::Exited {
                    code: Some(0),
                    stderr_tail: String::new(),
                })
                .unwrap();
                drop(tx);
                let t0 = Instant::now();
                while (app.busy(worker_sid) || !app.closing.is_empty())
                    && t0.elapsed() < Duration::from_secs(5)
                {
                    app.pump();
                    app.send_queued();
                    std::thread::sleep(Duration::from_millis(2));
                }
                app
            } else {
                app.sync_saved_queues();
                let saved: Store =
                    serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
                let mut reopened = App::new(saved, None, None);
                reopened.swarm.root = dir.path().join("swarms");
                reopened.load_swarms();
                reopened
            };

            if !active_app.waiting_held.is_empty()
                || !active_app.has_held_queued(worker_sid)
                || active_app.busy(worker_sid)
            {
                return Err(
                    "precondition failed: expected empty waiting_held and held queued".into(),
                );
            }

            let msg_count_before = active_app.store.session(worker_sid).unwrap().messages.len();
            let cursor_before = cursors::load(&eng_dir, "worker");

            let mention_entry = Board::at(&eng_dir)
                .append(Entry::post(
                    COORDINATOR,
                    mention_msg,
                    vec![Mention {
                        to: "worker".into(),
                        via: Via::Name,
                    }],
                ))
                .unwrap();

            for &op in call_perm {
                match op {
                    0 => {
                        let mut eng = active_app.swarm.engines.remove(&swarm_id).unwrap();
                        eng.poll(&mut active_app).unwrap();
                        active_app.swarm.engines.insert(swarm_id.clone(), eng);
                        active_app.swarm_pump(&[], true);
                        active_app.send_queued();
                    }
                    1 => Host::send(&mut active_app, worker_sid, direct_host),
                    2 => active_app.send_from_swarm(worker_sid, direct_swarm.clone()),
                    _ => unreachable!(),
                }
            }

            if active_app.busy(worker_sid)
                || !active_app.queue_held.contains(&worker_sid)
                || active_app
                    .queued
                    .get(&worker_sid)
                    .cloned()
                    .unwrap_or_default()
                    != expected_queued
                || active_app.swarm.rings.contains_key(&worker_sid)
                || active_app.store.session(worker_sid).unwrap().messages.len() != msg_count_before
                || cursors::load(&eng_dir, "worker") != cursor_before
            {
                return Err("swarm wake bypassed queue_held while queued non-empty".into());
            }

            active_app.queue_held.remove(&worker_sid);
            let t1 = Instant::now();
            while (active_app.busy(worker_sid)
                || !active_app.closing.is_empty()
                || active_app.queued.contains_key(&worker_sid)
                || cursors::load(&eng_dir, "worker") < mention_entry.n)
                && t1.elapsed() < Duration::from_secs(10)
            {
                active_app.pump();
                active_app.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            if cursors::load(&eng_dir, "worker") < mention_entry.n {
                return Err("board mention was never delivered after releasing queue_held".into());
            }

            let user_turns: Vec<String> = active_app
                .store
                .session(worker_sid)
                .unwrap()
                .messages
                .iter()
                .filter_map(|m| match m {
                    Msg::User { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect();
            if user_turns.len() != expected_queued.len() + 1 {
                return Err(format!("unexpected turn count: {user_turns:?}"));
            }
            for (i, q) in expected_queued.iter().enumerate() {
                if &user_turns[i] != q {
                    return Err(format!("FIFO mismatch at {i}: {user_turns:?}"));
                }
            }
            if !user_turns.last().is_some_and(|t| t.contains(mention_msg)) {
                return Err(format!("mention turn missing at end: {user_turns:?}"));
            }
            if active_app.has_held_queued(worker_sid) {
                return Err("has_held_queued remained true after draining queue".into());
            }

            active_app.drop_runs(coord_sid);
            active_app.drop_runs(worker_sid);
            Ok(())
        },
    );
}

#[test]
fn prop_r3_z5_3_active_workspace_dir_uses_swarm_cwd_and_work_drop_clears() {
    use crate::swarm::engine::Host;
    use crate::swarm::roster::{Role, Workspace};
    use crate::swarm::worktree::Work;

    // 1. Propriedade pura sobre `active_workspace_dir(&proj)` para combinações de projeto,
    //    `SwarmLink`, `Work`, e `cwd`.
    crate::prop_harness::check_no_shrink(
        "prop_r3_z5_3_active_ws_dir",
        32,
        |r| {
            let same_project = r.bool();
            let has_swarm = r.bool();
            let has_work = r.bool();
            let has_cwd = r.bool();
            let role = *r.pick(&[Role::Coordinator, Role::Worker]);
            let ws_kind = *r.pick(&[Workspace::Same, Workspace::Copy]);
            let suffix = r.ident(6);
            (
                same_project,
                has_swarm,
                has_work,
                has_cwd,
                role,
                ws_kind,
                suffix,
            )
        },
        |(same_project, has_swarm, has_work, has_cwd, role, ws_kind, suffix)| {
            let mut st = Store::default();
            let pid_a = st.add_project(
                "A",
                PathBuf::from(format!("/tmp/proj-a-{suffix}")),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let pid_b = st.add_project(
                "B",
                PathBuf::from(format!("/tmp/proj-b-{suffix}")),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let sid = st.add_session(if *same_project { pid_a } else { pid_b });
            let wt_dir = PathBuf::from(format!("/tmp/wt-{suffix}"));
            {
                let s = st.session_mut(sid).unwrap();
                if *has_swarm {
                    s.swarm = Some(store::SwarmLink::new(
                        format!("sw-{suffix}"),
                        "guest",
                        *role,
                    ));
                }
                if *has_work {
                    s.work = Some(Work {
                        kind: *ws_kind,
                        root: wt_dir.clone(),
                        cwd: wt_dir.clone(),
                        branch: format!("slim/{suffix}"),
                        base: "deadbeef".into(),
                        landed: String::new(),
                    });
                }
                if *has_cwd {
                    s.cwd = Some(wt_dir.clone());
                }
            }
            st.selected_session = Some(sid);
            let app = App::new(st, None, None);
            let proj_a = app.store.project(pid_a).unwrap().clone();

            let expected = if *same_project && (*has_swarm || *has_work) && *has_cwd {
                wt_dir
            } else {
                proj_a.path.clone()
            };
            let got = app.active_workspace_dir(&proj_a);
            if got != expected {
                return Err(format!(
                    "active_workspace_dir mismatch: got {got:?}, expected {expected:?}"
                ));
            }
            if *same_project && (*has_swarm || *has_work) && *has_cwd {
                let s = app.store.session(sid).unwrap();
                if app.run_cwd(s).as_ref() != Some(&got) {
                    return Err("active_workspace_dir diverged from run_cwd".into());
                }
            }
            Ok(())
        },
    );

    // 2. Propriedade com worktree git real: `Host::work_drop` limpa `s.work` e `s.cwd`,
    //    fazendo `active_workspace_dir` voltar para `proj.path`.
    let seed = crate::util::SeedGitRepo::new("seed-r3-z5-3", &[("README.md", "seed\n")]);
    let seq = std::cell::Cell::new(0usize);
    crate::prop_harness::check_no_shrink(
        "prop_r3_z5_3_work_drop_clears_cwd",
        4,
        |r| {
            let idx = seq.get();
            seq.set(idx + 1);
            let member = format!("w_{}", r.ident(5));
            let ws_kind = match idx {
                0 => Workspace::Copy,
                1 => Workspace::Clone,
                _ => *r.pick(&[Workspace::Copy, Workspace::Clone]),
            };
            (member, ws_kind)
        },
        |(member, ws_kind)| {
            let dir = crate::util::TestDir::new("prop-r3-z5-3");
            let proj_dir = dir.path().join("proj");
            seed.clone_to(&proj_dir);

            let mut st = Store::default();
            let pid = st.add_project("P", proj_dir.clone(), AgentKind::Mock, Autonomy::Edit);
            let coord_sid = st.add_session(pid);
            let mut app = App::new(st, None, None);
            app.swarm.root = dir.path().join("swarms");
            if app.swarm_on_send(coord_sid, "/swarm test").is_none() {
                return Err("swarm_on_send failed".into());
            }
            let swarm_id = app
                .store
                .session(coord_sid)
                .unwrap()
                .swarm
                .clone()
                .unwrap()
                .id;
            let spec = crate::swarm::roster::MemberSpec {
                name: member.clone(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: crate::swarm::mentions::COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Mock,
                workspace: *ws_kind,
                readonly: false,
                with: String::new(),
                channels: Vec::new(),
            };
            let worker_sid = Host::create_session(&mut app, &swarm_id, &spec, None)
                .map_err(|e| format!("create_session: {e}"))?;

            app.store.selected_session = Some(worker_sid);
            let proj = app.store.project(pid).unwrap().clone();
            let wt_cwd = app
                .store
                .session(worker_sid)
                .and_then(|s| s.cwd.clone())
                .ok_or_else(|| "worker cwd missing before drop".to_string())?;
            if app.active_workspace_dir(&proj) != wt_cwd {
                return Err("active_workspace_dir did not use worker worktree cwd".into());
            }

            Host::work_drop(&mut app, worker_sid).map_err(|e| format!("work_drop: {e}"))?;
            let s = app.store.session(worker_sid).unwrap();
            if s.work.is_some() || s.cwd.is_some() {
                return Err("work_drop did not clear work and cwd".into());
            }
            if app.active_workspace_dir(&proj) != proj.path {
                return Err(
                    "active_workspace_dir did not revert to proj.path after work_drop".into(),
                );
            }

            app.drop_runs(coord_sid);
            app.drop_runs(worker_sid);
            Ok(())
        },
    );
}

#[test]
fn prop_r4_z5_2_take_to_terminal_recreates_stale_cwd_pty() {
    let ctx = headless();
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = || {
        let v = time.get() + 0.05;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r4_z5_2_take_to_terminal_cwd",
        8,
        |r| {
            r.vec_of(2, 4, |rng| {
                (rng.bool(), rng.bool(), format!("echo {}", rng.ident(8)))
            })
        },
        |steps| {
            let dir = crate::util::TestDir::new("prop-r4-z5-2");
            let dir_a = dir.path().join("main");
            let dir_b = dir.path().join("worktree");
            std::fs::create_dir_all(&dir_a).unwrap();
            std::fs::create_dir_all(&dir_b).unwrap();
            let dir_a_canon = std::fs::canonicalize(&dir_a).unwrap_or(dir_a);
            let dir_b_canon = std::fs::canonicalize(&dir_b).unwrap_or(dir_b);

            let mut st = Store::default();
            st.settings.reduce_motion = true;
            let pid = st.add_project("p", dir_a_canon.clone(), AgentKind::Mock, Autonomy::Edit);
            let s1 = st.add_session(pid);
            let s2 = st.add_session(pid);
            {
                let s = st.session_mut(s2).unwrap();
                s.cwd = Some(dir_b_canon.clone());
                s.work = Some(crate::swarm::worktree::Work {
                    kind: crate::swarm::roster::Workspace::Copy,
                    root: dir_b_canon.clone(),
                    cwd: dir_b_canon.clone(),
                    branch: "slim/prop-term".into(),
                    base: "deadbeef".into(),
                    landed: String::new(),
                });
            }
            st.selected_session = Some(s1);
            st.settings.show_workspace = true;

            let mut app = App::new(st, None, None);
            app.ws.tab = Some(WsTab::Terminal);

            let step = |app: &mut App| {
                let mut out = ctx.run_ui(input(next_t(), Vec::new()), |ui| app.frame(ui));
                out.textures_delta.clear();
            };

            step(&mut app);
            if app.term.sessions.get(&pid).map(Vec::len) != Some(1) {
                return Err("initial terminal PTY did not spawn".into());
            }

            let mut cur_dir = dir_a_canon.clone();
            for (use_wt, hide_panel, cmd) in steps {
                let (target_sid, target_dir) = if *use_wt {
                    (s2, &dir_b_canon)
                } else {
                    (s1, &dir_a_canon)
                };
                let prev_id = app.term.sessions[&pid][0].id;
                if *hide_panel {
                    app.store.settings.show_workspace = false;
                }
                app.store.selected_session = Some(target_sid);
                app.take_to_terminal(cmd.clone());

                let tabs = app
                    .term
                    .sessions
                    .get(&pid)
                    .ok_or_else(|| "missing term session after take_to_terminal".to_string())?;
                if tabs.len() != 1
                    || tabs[0].cwd != *target_dir
                    || tabs[0].pending_text() != Some(cmd.as_str())
                {
                    return Err(format!(
                        "stale or missing PTY immediately after take_to_terminal: len={} cwd={:?} exp={:?} pending={:?}",
                        tabs.len(),
                        tabs.first().map(|t| &t.cwd),
                        target_dir,
                        tabs.first().and_then(|t| t.pending_text())
                    ));
                }
                let expected_same_id = &cur_dir == target_dir;
                if expected_same_id && tabs[0].id != prev_id {
                    return Err("recreated PTY even though cwd did not change".into());
                }
                if !expected_same_id && tabs[0].id == prev_id {
                    return Err("reused stale-cwd PTY instead of recreating".into());
                }
                let active_id = tabs[0].id;

                step(&mut app);
                let tabs_after = &app.term.sessions[&pid];
                if tabs_after.len() != 1
                    || tabs_after[0].cwd != *target_dir
                    || tabs_after[0].id != active_id
                    || tabs_after[0].pending_text().is_some()
                {
                    return Err(
                        "terminal_tab dropped queued command or recreated fresh PTY on next frame"
                            .into(),
                    );
                }
                cur_dir = target_dir.clone();
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r5_z5_3_transcript_retry_and_fix_respect_waiting_held_and_release_queue_held() {
    let drain = |app: &mut App, sid: u64| {
        let t0 = Instant::now();
        while (app.busy(sid) || !app.closing.is_empty() || app.queued.contains_key(&sid))
            && t0.elapsed() < Duration::from_secs(10)
        {
            app.pump();
            app.send_queued();
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    crate::prop_harness::check_no_shrink(
        "prop_r5_z5_3_retry_fix_queue_held",
        16,
        |r| {
            let is_retry = r.bool();
            let with_waiting_held = r.bool();
            let queued = r.vec_of(1, 3, |rng| format!("fila-{}", rng.ident(6)));
            let prompt = format!("acao-{}", r.ident(6));
            (is_retry, with_waiting_held, queued, prompt)
        },
        |(is_retry, with_waiting_held, queued, prompt)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let time = std::cell::Cell::new(0.0_f64);
            let next_t = || {
                let v = time.get() + 0.05;
                time.set(v);
                v
            };
            let (mut app, sid, dir) = mock_app("prop-r5-z5-3");
            app.store.selected_session = Some(sid);
            app.store.settings.reduce_motion = true;
            {
                let s = app.store.session_mut(sid).unwrap();
                s.messages = if *is_retry {
                    vec![
                        Msg::User {
                            text: prompt.clone(),
                            at_ms: 1,
                            model: String::new(),
                        },
                        Msg::Status {
                            text: "Erro ao executar".into(),
                            is_error: true,
                            at_ms: 2,
                        },
                    ]
                } else {
                    vec![
                        Msg::User {
                            text: prompt.clone(),
                            at_ms: 1,
                            model: String::new(),
                        },
                        Msg::Tool {
                            id: "t1".into(),
                            name: "Bash".into(),
                            input: r#"{"command":"false"}"#.into(),
                            output: Some("exit 1\nboom".into()),
                            is_error: true,
                            started_ms: 1,
                            ended_ms: 2,
                        },
                    ]
                };
            }

            if *with_waiting_held {
                let held_prompt = format!("retida-{}", prompt);
                app.waiting_held.insert(sid, held_prompt.clone());
                app.waiting_held_labels.insert(sid, held_prompt.clone());
                app.queue_held.insert(sid);
                app.queued.insert(sid, queued.clone());
                let msg_count_before = app.store.session(sid).unwrap().messages.len();

                // Mesmo com `fix_request_id` injetado diretamente, `transcript` tem de bloquear via `send_inner`
                // e manter `waiting_held` e `queue_held` intactos; tampouco expõe "Tentar de novo" / "Pedir para corrigir".
                if !*is_retry {
                    ctx.data_mut(|d| {
                        d.insert_temp(crate::app::widgets::fix_request_id(), "corrija".to_string())
                    });
                }
                let out = run_frame(&ctx, next_t(), |ui| app.transcript(ui, sid));
                let nodes = out
                    .platform_output
                    .accesskit_update
                    .ok_or_else(|| "missing accesskit".to_string())?
                    .nodes;
                if nodes.iter().any(|(_, n)| {
                    n.role() == egui::accesskit::Role::Button
                        && matches!(
                            n.label(),
                            Some("Tentar de novo") | Some("Pedir para corrigir")
                        )
                }) {
                    let _ = std::fs::remove_dir_all(dir);
                    return Err(
                        "transcript exposed retry/fix button while waiting_held active".into(),
                    );
                }
                if app.busy(sid)
                    || !app.queue_held.contains(&sid)
                    || app.waiting_held.get(&sid).map(String::as_str) != Some(held_prompt.as_str())
                    || app.store.session(sid).unwrap().messages.len() != msg_count_before
                {
                    let _ = std::fs::remove_dir_all(dir);
                    return Err("waiting_held was bypassed or queue_held released".into());
                }
                let _ = std::fs::remove_dir_all(dir);
                return Ok(());
            }

            app.queued.insert(sid, queued.clone());
            app.queue_held.insert(sid);

            let btn_label = if *is_retry {
                "Tentar de novo"
            } else {
                let hdr_out = run_frame(&ctx, next_t(), |ui| app.transcript(ui, sid));
                let hdr_nodes = hdr_out
                    .platform_output
                    .accesskit_update
                    .ok_or_else(|| "missing work header accesskit".to_string())?
                    .nodes;
                let hdr_bounds = hdr_nodes
                    .into_iter()
                    .find(|(_, n)| {
                        n.label().is_some_and(|l| {
                            l.contains("passo falhou") || l.contains("passos falharam")
                        })
                    })
                    .and_then(|(_, n)| n.bounds())
                    .ok_or_else(|| "missing failed work header".to_string())?;
                let hdr_pos = egui::pos2(
                    ((hdr_bounds.x0 + hdr_bounds.x1) * 0.5) as f32,
                    ((hdr_bounds.y0 + hdr_bounds.y1) * 0.5) as f32,
                );
                click_at(&ctx, hdr_pos, next_t(), |ui| app.transcript(ui, sid));
                let _ = run_frame(&ctx, next_t(), |ui| app.transcript(ui, sid));
                "Pedir para corrigir"
            };

            let out = run_frame(&ctx, next_t(), |ui| app.transcript(ui, sid));
            let nodes = out
                .platform_output
                .accesskit_update
                .ok_or_else(|| "missing action button accesskit".to_string())?
                .nodes;
            let bounds = nodes
                .into_iter()
                .find(|(_, n)| {
                    n.role() == egui::accesskit::Role::Button && n.label() == Some(btn_label)
                })
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| format!("missing button {btn_label}"))?;
            let pos = egui::pos2(
                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                ((bounds.y0 + bounds.y1) * 0.5) as f32,
            );
            click_at(&ctx, pos, next_t(), |ui| app.transcript(ui, sid));

            if !app.busy(sid) || app.queue_held.contains(&sid) {
                let _ = std::fs::remove_dir_all(dir);
                return Err(format!(
                    "{btn_label} did not start turn or left queue_held stuck: busy={} held={}",
                    app.busy(sid),
                    app.queue_held.contains(&sid)
                ));
            }

            drain(&mut app, sid);
            if app.queued.contains_key(&sid) {
                let _ = std::fs::remove_dir_all(dir);
                return Err("queued items did not drain after retry/fix".into());
            }

            let assistant_replies: Vec<String> = app
                .store
                .session(sid)
                .unwrap()
                .messages
                .iter()
                .filter_map(|m| match m {
                    Msg::Assistant { text } => Some(text.clone()),
                    _ => None,
                })
                .collect();
            for q in queued {
                let expected = format!("Recebi: {q}");
                if !assistant_replies.iter().any(|r| r == &expected) {
                    let _ = std::fs::remove_dir_all(dir);
                    return Err(format!(
                        "missing queued reply {expected} in {assistant_replies:?}"
                    ));
                }
            }

            let _ = std::fs::remove_dir_all(dir);
            Ok(())
        },
    );
}

#[test]
fn prop_r6_z5_1_host_send_and_rings_respect_waiting_held_and_wake_stopped_member() {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::cursors;
    use crate::swarm::engine::Host;
    use crate::swarm::mentions::{COORDINATOR, Mention, Via};
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    crate::prop_harness::check_no_shrink(
        "prop_r6_z5_1_swarm_waiting_held",
        16,
        |r| {
            let waiting_msg = format!("espera-{}", r.ident(6));
            let queued_msgs = r.vec_of(0, 2, |rng| format!("fila-{}", rng.ident(6)));
            let mention_msg = format!("@worker siga-{}", r.ident(6));
            let direct_host = format!("host-{}", r.ident(6));
            let direct_swarm = format!("swarm-{}", r.ident(6));
            let ring_msg = format!("ring-{}", r.ident(6));
            let perm = r.permutation(3);
            let second_mention = format!("@worker depois-stop-{}", r.ident(6));
            (
                waiting_msg,
                queued_msgs,
                mention_msg,
                direct_host,
                direct_swarm,
                ring_msg,
                perm,
                second_mention,
            )
        },
        |(
            waiting_msg,
            queued_msgs,
            mention_msg,
            direct_host,
            direct_swarm,
            ring_msg,
            perm,
            second_mention,
        )| {
            let dir = crate::util::TestDir::new("prop-r6-z5-1");
            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Mock,
                Autonomy::Edit,
            );
            let coord_sid = st.add_session(pid);
            let mut app = App::new(st, None, None);
            app.swarm.root = dir.path().join("swarms");

            if app.swarm_on_send(coord_sid, "/swarm test").is_none() {
                return Err("swarm_on_send failed".into());
            }
            let swarm_id = app
                .store
                .session(coord_sid)
                .unwrap()
                .swarm
                .clone()
                .unwrap()
                .id;
            let worker_spec = MemberSpec {
                name: "worker".into(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Mock,
                workspace: Workspace::Same,
                readonly: false,
                with: String::new(),
                channels: Vec::new(),
            };
            let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None)
                .map_err(|e| format!("create_session: {e}"))?;
            let eng_dir = {
                let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
                Board::at(&eng.dir)
                    .append(Entry::control(
                        APP,
                        Control::Add {
                            member: MemberSpec {
                                session_id: worker_sid,
                                ..worker_spec
                            },
                        },
                    ))
                    .unwrap();
                eng.poll(&mut app).unwrap();
                let d = eng.dir.clone();
                app.swarm.engines.insert(swarm_id.clone(), eng);
                d
            };

            app.closing.insert(
                worker_sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app.send(worker_sid, waiting_msg.clone());
            for q in queued_msgs {
                app.enqueue(worker_sid, q.clone());
            }
            let expected_queued = app.queued.get(&worker_sid).cloned().unwrap_or_default();
            app.sync_saved_queues();
            if let Some((h, _)) = app.closing.remove(&worker_sid) {
                h.stop();
            }

            let saved: Store =
                serde_json::from_str(&serde_json::to_string(&app.store).unwrap()).unwrap();
            let mut reopened = App::new(saved, None, None);
            reopened.swarm.root = dir.path().join("swarms");
            reopened.load_swarms();

            if reopened.waiting_held.get(&worker_sid).map(String::as_str)
                != Some(waiting_msg.as_str())
                || !reopened.queue_held.contains(&worker_sid)
                || reopened.busy(worker_sid)
            {
                return Err("restore_queues did not populate waiting_held and queue_held".into());
            }

            let msg_count_before = reopened.store.session(worker_sid).unwrap().messages.len();
            let cursor_before = cursors::load(&eng_dir, "worker");

            let mention_entry = Board::at(&eng_dir)
                .append(Entry::post(
                    COORDINATOR,
                    mention_msg,
                    vec![Mention {
                        to: "worker".into(),
                        via: Via::Name,
                    }],
                ))
                .unwrap();

            for &op in perm {
                match op {
                    0 => {
                        let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
                        eng.poll(&mut reopened).unwrap();
                        reopened.swarm.engines.insert(swarm_id.clone(), eng);
                        reopened.swarm_pump(&[], true);
                        reopened.send_queued();
                    }
                    1 => Host::send(&mut reopened, worker_sid, direct_host),
                    2 => reopened.send_from_swarm(worker_sid, direct_swarm.clone()),
                    _ => unreachable!(),
                }
            }

            if reopened.waiting_held.get(&worker_sid).map(String::as_str)
                != Some(waiting_msg.as_str())
                || !reopened.queue_held.contains(&worker_sid)
                || reopened.busy(worker_sid)
                || reopened.swarm.rings.contains_key(&worker_sid)
                || reopened.store.session(worker_sid).unwrap().messages.len() != msg_count_before
                || cursors::load(&eng_dir, "worker") != cursor_before
            {
                return Err("swarm wake bypassed waiting_held".into());
            }

            // `swarm.rings` em `coord_sid` também não pode drenar sob `queue_held` ou `closing`.
            reopened.swarm.rings.insert(coord_sid, ring_msg.clone());
            reopened.queue_held.insert(coord_sid);
            reopened.send_queued();
            if reopened.swarm.rings.get(&coord_sid).map(String::as_str) != Some(ring_msg.as_str()) {
                return Err("send_queued drained swarm.rings while queue_held".into());
            }
            reopened.queue_held.remove(&coord_sid);
            reopened.closing.insert(
                coord_sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            reopened.send_queued();
            if reopened.swarm.rings.get(&coord_sid).map(String::as_str) != Some(ring_msg.as_str()) {
                return Err("send_queued drained swarm.rings while closing".into());
            }
            if let Some((h, _)) = reopened.closing.remove(&coord_sid) {
                h.stop();
            }
            reopened.swarm.rings.remove(&coord_sid);

            // Solta `queue_held`: executa `waiting_msg`, depois `queued_msgs`, depois `mention_msg` com `Msg::User` próprio.
            reopened.queue_held.remove(&worker_sid);
            let t0 = Instant::now();
            while (reopened.busy(worker_sid)
                || !reopened.closing.is_empty()
                || reopened.waiting_held.contains_key(&worker_sid)
                || reopened.queued.contains_key(&worker_sid)
                || cursors::load(&eng_dir, "worker") < mention_entry.n)
                && t0.elapsed() < Duration::from_secs(10)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            if cursors::load(&eng_dir, "worker") < mention_entry.n {
                return Err("mention not delivered after releasing queue_held".into());
            }

            let turns: Vec<(String, Vec<String>)> = {
                let mut out: Vec<(String, Vec<String>)> = Vec::new();
                for m in &reopened.store.session(worker_sid).unwrap().messages {
                    match m {
                        Msg::User { text, .. } => out.push((text.clone(), Vec::new())),
                        Msg::Assistant { text } => {
                            if let Some(last) = out.last_mut() {
                                last.1.push(text.clone());
                            }
                        }
                        _ => {}
                    }
                }
                out
            };
            if turns.len() != 2 + expected_queued.len() || turns[0].0 != *waiting_msg {
                return Err(format!("turn order/count mismatch: {turns:?}"));
            }
            let expected_waiting_reply = format!("Recebi: {waiting_msg}");
            if !turns[0].1.iter().any(|r| r == &expected_waiting_reply) {
                return Err(format!("missing reply for waiting_msg: {turns:?}"));
            }
            let queued_positions: Vec<usize> = expected_queued
                .iter()
                .filter_map(|q| turns[1..].iter().position(|(t, _)| t == q))
                .collect();
            if queued_positions.len() != expected_queued.len()
                || !queued_positions.windows(2).all(|w| w[0] < w[1])
            {
                return Err(format!("queued FIFO mismatch: {turns:?}"));
            }
            let mention_turn = turns
                .iter()
                .skip(1)
                .find(|(t, _)| t.contains(mention_msg))
                .ok_or_else(|| format!("mention turn missing: {turns:?}"))?;
            if !mention_turn
                .1
                .iter()
                .any(|r| r.starts_with("Recebi: Board: 1 new message for you"))
            {
                return Err(format!("mention turn missing board reply: {turns:?}"));
            }

            // Membro parado via `App::stop` (sem `waiting_held` nem `queued`) continua acordável por nova menção.
            let (h, tx) = crate::slim::scripted_run();
            reopened.runs.insert(worker_sid, h);
            reopened.stop(worker_sid);
            tx.send(AgentEvent::Exited {
                code: Some(0),
                stderr_tail: String::new(),
            })
            .unwrap();
            drop(tx);
            let t1 = Instant::now();
            while (reopened.busy(worker_sid) || !reopened.closing.is_empty())
                && t1.elapsed() < Duration::from_secs(5)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            if reopened.queue_held.contains(&worker_sid) {
                return Err("queue_held stuck after stopped member finished closing".into());
            }

            let wake2 = Board::at(&eng_dir)
                .append(Entry::post(
                    COORDINATOR,
                    second_mention,
                    vec![Mention {
                        to: "worker".into(),
                        via: Via::Name,
                    }],
                ))
                .unwrap();
            {
                let mut eng = reopened.swarm.engines.remove(&swarm_id).unwrap();
                eng.poll(&mut reopened).unwrap();
                reopened.swarm.engines.insert(swarm_id.clone(), eng);
            }
            if !reopened.busy(worker_sid) {
                return Err("stopped member did not wake on new board mention".into());
            }
            Host::send(&mut reopened, worker_sid, ring_msg);
            if !reopened.swarm.rings.contains_key(&worker_sid) {
                return Err("ring was not queued during resumed turn".into());
            }
            let t2 = Instant::now();
            while (reopened.busy(worker_sid)
                || !reopened.closing.is_empty()
                || !reopened.swarm.rings.is_empty()
                || cursors::load(&eng_dir, "worker") < wake2.n)
                && t2.elapsed() < Duration::from_secs(10)
            {
                reopened.pump();
                reopened.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            if cursors::load(&eng_dir, "worker") < wake2.n
                || !reopened.swarm.rings.is_empty()
                || reopened.queue_held.contains(&worker_sid)
            {
                return Err("stopped member did not complete resumed turn or ring".into());
            }

            reopened.drop_runs(coord_sid);
            reopened.drop_runs(worker_sid);
            Ok(())
        },
    );
}

#[test]
fn prop_r8_z5_1_open_project_file_suffix_fallback_reads_target_ws_saved() {
    let ctx = headless();

    crate::prop_harness::check_no_shrink(
        "prop_r8_z5_1_open_file_ws_saved",
        32,
        |r| {
            let n_proj = r.range(2, 4);
            let target_idx = r.usize(n_proj);
            let active_idx = (target_idx + 1 + r.usize(n_proj - 1)) % n_proj;
            let stale_dir_mismatch = r.bool();
            let stems: Vec<String> = (0..n_proj)
                .map(|i| format!("file_{i}_{}.rs", r.ident(5)))
                .collect();
            (n_proj, target_idx, active_idx, stale_dir_mismatch, stems)
        },
        |(n_proj, target_idx, active_idx, stale_dir_mismatch, stems)| {
            let dir = crate::util::TestDir::new("prop-r8-z5-1");
            let mut st = Store::default();
            st.settings.reduce_motion = true;

            let mut pdirs = Vec::with_capacity(*n_proj);
            let mut pids = Vec::with_capacity(*n_proj);
            let mut sids = Vec::with_capacity(*n_proj);
            let mut rels = Vec::with_capacity(*n_proj);

            for (i, stem) in stems.iter().enumerate().take(*n_proj) {
                let pdir = dir.path().join(format!("proj-{i}"));
                let sub = format!("sub_{i}");
                std::fs::create_dir_all(pdir.join(&sub)).unwrap();
                let rel = format!("{sub}/{stem}");
                std::fs::write(pdir.join(&rel), format!("pub fn f{i}() {{}}\n")).unwrap();
                let pid = st.add_project(
                    &format!("P{i}"),
                    pdir.clone(),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                let sid = st.add_session(pid);
                pdirs.push(pdir);
                pids.push(pid);
                sids.push(sid);
                rels.push(rel);
            }

            let mut app = App::new(st, None, None);
            for i in 0..*n_proj {
                if i == *active_idx {
                    continue;
                }
                app.switch_ws_project(pids[i]);
                app.ws.dir = Some(if i == *target_idx && *stale_dir_mismatch {
                    pdirs[*active_idx].clone()
                } else {
                    pdirs[i].clone()
                });
                app.ws.tree.all_files = Some(vec![rels[i].clone()]);
            }
            app.switch_ws_project(pids[*active_idx]);
            app.ws.dir = Some(pdirs[*active_idx].clone());
            app.ws.tree.all_files = Some(vec![rels[*active_idx].clone()]);

            // Com o painel fechado, selecionar sessão do projeto alvo deixa `app.ws.project == pids[active_idx]`.
            app.store.settings.show_workspace = false;
            app.select_session(sids[*target_idx]);
            if app.ws.project != Some(pids[*active_idx]) {
                return Err("precondition failed: ws.project switched while panel closed".into());
            }

            // Arquivo que só existe em `active_idx` não pode vazar para `target_idx`.
            app.open_project_file(&ctx, sids[*target_idx], &stems[*active_idx]);
            if app.ws.project != Some(pids[*active_idx]) || app.store.settings.show_workspace {
                return Err(
                    "suffix fallback leaked file from active ws project into target project".into(),
                );
            }
            app.toasts.clear();

            // Sufixo do projeto alvo: lê `ws_saved[target]` se `w.dir` bater com `target_root`.
            app.open_project_file(&ctx, sids[*target_idx], &stems[*target_idx]);
            if *stale_dir_mismatch {
                if app.ws.project != Some(pids[*active_idx]) || app.store.settings.show_workspace {
                    return Err(
                        "suffix fallback trusted ws_saved entry with mismatched w.dir".into(),
                    );
                }
            } else {
                let expected_full = pdirs[*target_idx].join(&rels[*target_idx]);
                if app.ws.project != Some(pids[*target_idx])
                    || app.ws.tab != Some(WsTab::Files)
                    || !app.store.settings.show_workspace
                    || app.ws.preview.file.as_deref() != Some(expected_full.as_path())
                    || !app.toasts.is_empty()
                {
                    return Err(format!(
                        "suffix fallback failed on ws_saved: proj={:?} tab={:?} open={} preview={:?} toasts={}",
                        app.ws.project,
                        app.ws.tab,
                        app.store.settings.show_workspace,
                        app.ws.preview.file,
                        app.toasts.len()
                    ));
                }
            }

            Ok(())
        },
    );
}

#[test]
fn prop_r1_z6_1_sidebar_project_drag_and_drop_compensates_shift_and_materializes_sort() {
    // Parte 1: Propriedade pura sobre Store::reorder_projects e resolve_project_drop across
    // permutações aleatórias, ordens visuais (Manual/Alphabetical/Recent) e direções de arrasto.
    crate::prop_harness::check_no_shrink(
        "prop_r1_z6_1_drop_math",
        128,
        |r| {
            let n = r.range(2, 10);
            let perm = r.permutation(n);
            let sort = *r.pick(&[
                store::SortOrder::Manual,
                store::SortOrder::Alphabetical,
                store::SortOrder::Recent,
            ]);
            let drag_vis = r.usize(n);
            let anchor_vis = r.usize(n);
            let after = r.bool();
            let names: Vec<String> = (0..n)
                .map(|i| format!("Proj_{}_{}", r.ident(4), i))
                .collect();
            let times: Vec<u64> = (0..n)
                .map(|i| 1000 + (i as u64) * 37 + r.usize(20) as u64)
                .collect();
            (n, perm, sort, drag_vis, anchor_vis, after, names, times)
        },
        |(n, perm, sort, drag_vis, anchor_vis, after, names, times)| {
            let mut st = Store::default();
            let mut ids = Vec::with_capacity(*n);
            for i in 0..*n {
                let id = st.add_project(
                    &names[i],
                    PathBuf::from(format!("/tmp/p{i}")),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                st.projects[i].created_ms = times[i];
                ids.push(id);
            }
            // Valida reorder_projects para permutação válida e rejeição de entradas inválidas.
            let expected_perm_ids: Vec<u64> = perm.iter().map(|&idx| ids[idx]).collect();
            st.reorder_projects(perm);
            let got_perm_ids: Vec<u64> = st.projects.iter().map(|p| p.id).collect();
            if got_perm_ids != expected_perm_ids {
                return Err(format!(
                    "reorder_projects mismatch: {got_perm_ids:?} != {expected_perm_ids:?}"
                ));
            }
            for &id in &expected_perm_ids {
                if st.project(id).map(|p| p.id) != Some(id) {
                    return Err("store.project desincronizado após reorder_projects".into());
                }
            }
            // Entradas inválidas não mutam.
            st.reorder_projects(&[0]);
            if *n >= 2 {
                let mut dup = vec![0; *n];
                dup[0] = 0;
                dup[1] = 0;
                st.reorder_projects(&dup);
            }
            if st.projects.iter().map(|p| p.id).collect::<Vec<_>>() != expected_perm_ids {
                return Err("reorder_projects mutou em entrada inválida".into());
            }

            st.settings.sort = *sort;
            let order = st.sorted_project_order();
            let vis_ids: Vec<u64> = order.iter().map(|&idx| st.projects[idx].id).collect();
            let drag_id = vis_ids[*drag_vis];
            let anchor_id = vis_ids[*anchor_vis];

            let (from, to) = super::sidebar::resolve_project_drop(
                &st.projects,
                &order,
                drag_id,
                anchor_id,
                *after,
            )
            .ok_or_else(|| "resolve_project_drop returned None".to_string())?;
            if from != *drag_vis {
                return Err(format!("from={from} != drag_vis={drag_vis}"));
            }

            st.reorder_projects(&order);
            st.settings.sort = store::SortOrder::Manual;
            st.move_project_to(drag_id, to);

            // Modelo oráculo na lista visual:
            let mut oracle: Vec<u64> = vis_ids
                .iter()
                .copied()
                .filter(|&id| id != drag_id)
                .collect();
            if drag_id == anchor_id {
                oracle.insert(*drag_vis, drag_id);
            } else {
                let anchor_pos = oracle.iter().position(|&id| id == anchor_id).unwrap();
                let insert_at = if *after { anchor_pos + 1 } else { anchor_pos };
                oracle.insert(insert_at, drag_id);
            }
            let actual: Vec<u64> = st.projects.iter().map(|p| p.id).collect();
            if actual != oracle {
                return Err(format!(
                    "drop mismatch (sort={sort:?}, drag={drag_vis}, anchor={anchor_vis}, after={after}): got {actual:?}, expected {oracle:?}"
                ));
            }
            Ok(())
        },
    );

    // Parte 2: Drag-and-drop headless real em sidebar_lists.
    crate::prop_harness::check_no_shrink(
        "prop_r1_z6_1_headless_dnd",
        24,
        |r| {
            let n = r.range(3, 5);
            let sort = *r.pick(&[
                store::SortOrder::Manual,
                store::SortOrder::Alphabetical,
                store::SortOrder::Recent,
            ]);
            let drag_vis = r.usize(n);
            let mut anchor_vis = r.usize(n);
            if anchor_vis == drag_vis {
                anchor_vis = (drag_vis + 1) % n;
            }
            let after = r.bool();
            let perm = r.permutation(n);
            (n, sort, drag_vis, anchor_vis, after, perm)
        },
        |(n, sort, drag_vis, anchor_vis, after, perm)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let mut app = App::new(Store::default(), None, None);
            let labels = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
            for (i, &p_idx) in perm.iter().enumerate().take(*n) {
                let pid = app.store.add_project(
                    labels[p_idx],
                    PathBuf::from(format!("/tmp/dnd-{i}")),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                app.store.projects[i].created_ms = (p_idx as u64 + 1) * 100;
                let _ = pid;
            }
            app.store.settings.sort = *sort;
            let order = app.store.sorted_project_order();
            let vis_ids: Vec<u64> = order
                .iter()
                .map(|&idx| app.store.projects[idx].id)
                .collect();
            let vis_names: Vec<String> = order
                .iter()
                .map(|&idx| app.store.projects[idx].name.clone())
                .collect();

            let mut t = 0.0;
            let mut render = |app: &mut App, dt: f64| {
                t += dt;
                let mut full = ctx.run_ui(input(t, Vec::new()), |ui| {
                    ui.set_max_width(280.0);
                    app.sidebar_lists(ui, None);
                });
                full.textures_delta.clear();
                full
            };
            let _ = render(&mut app, 0.05);
            let out = render(&mut app, 0.5);
            let row_bounds = |name: &str| {
                out.platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("accesskit")
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.label() == Some(name) && node.role() == egui::accesskit::Role::Button
                    })
                    .and_then(|(_, node)| node.bounds())
                    .unwrap_or_else(|| panic!("row {name}"))
            };
            let fb = row_bounds(&vis_names[*drag_vis]);
            let ab = row_bounds(&vis_names[*anchor_vis]);
            let from = egui::pos2(
                ((fb.x0 + fb.x1) * 0.5) as f32,
                ((fb.y0 + fb.y1) * 0.5) as f32,
            );
            let a_cy = (ab.y0 + ab.y1) * 0.5;
            let to_y = if *after {
                (a_cy + ab.y1) * 0.5
            } else {
                (ab.y0 + a_cy) * 0.5
            };
            let to = egui::pos2(((ab.x0 + ab.x1) * 0.5) as f32, to_y as f32);

            let drag_id = vis_ids[*drag_vis];
            let anchor_id = vis_ids[*anchor_vis];
            let (exp_from, exp_to) = super::sidebar::resolve_project_drop(
                &app.store.projects,
                &order,
                drag_id,
                anchor_id,
                *after,
            )
            .ok_or_else(|| "resolve_project_drop returned None".to_string())?;

            let mut step = |events: Vec<egui::Event>, app: &mut App| {
                t += 0.05;
                let mut full = ctx.run_ui(input(t, events), |ui| {
                    ui.set_max_width(280.0);
                    app.sidebar_lists(ui, None);
                });
                full.textures_delta.clear();
            };
            step(vec![egui::Event::PointerMoved(from)], &mut app);
            step(
                vec![
                    egui::Event::PointerMoved(from),
                    egui::Event::PointerButton {
                        pos: from,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut app,
            );
            step(
                vec![egui::Event::PointerMoved(egui::pos2(
                    from.x,
                    (from.y + to.y) * 0.5,
                ))],
                &mut app,
            );
            step(vec![egui::Event::PointerMoved(to)], &mut app);
            step(
                vec![
                    egui::Event::PointerMoved(to),
                    egui::Event::PointerButton {
                        pos: to,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut app,
            );

            if exp_from == exp_to {
                if app.store.settings.sort != *sort {
                    return Err(format!(
                        "no-op drop changed sort from {sort:?} to {:?}",
                        app.store.settings.sort
                    ));
                }
                return Ok(());
            }

            let mut oracle: Vec<u64> = vis_ids
                .iter()
                .copied()
                .filter(|&id| id != drag_id)
                .collect();
            let a_pos = oracle.iter().position(|&id| id == anchor_id).unwrap();
            oracle.insert(if *after { a_pos + 1 } else { a_pos }, drag_id);

            let actual: Vec<u64> = app.store.projects.iter().map(|p| p.id).collect();
            if app.store.settings.sort != store::SortOrder::Manual || actual != oracle {
                return Err(format!(
                    "headless dnd failed (sort={:?}): got {:?}, expected {:?}, sort_after={:?}",
                    sort, actual, oracle, app.store.settings.sort
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r2_z6_1_deleting_last_custom_wallpaper_resets_filter_and_shows_builtins() {
    use crate::backdrop::{BackdropState, catalog::BackdropCategory};

    crate::prop_harness::check_no_shrink(
        "prop_r2_z6_1_custom_wallpaper_delete",
        12,
        |r| {
            let count = r.range(1, 4);
            let del_order = r.permutation(count);
            let names: Vec<String> = (0..count)
                .map(|i| format!("Custom_{}_{}", i, r.ident(5)))
                .collect();
            let orphan_filter_check = r.bool();
            (count, del_order, names, orphan_filter_check)
        },
        |(count, del_order, names, orphan_filter_check)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r2-z6-1");
            let mut items = Vec::new();
            for (i, name) in names.iter().enumerate().take(*count) {
                let fname = format!("custom_{i}.png");
                crate::save_png(
                    &dir.path().join(&fname),
                    &egui::ColorImage::filled(
                        [2, 2],
                        egui::Color32::from_rgb(20 + i as u8 * 40, 80, 180),
                    ),
                )
                .map_err(|e| format!("save_png: {e}"))?;
                items.push(format!(
                    r#"{{"id":"user:custom-{i}","name":"{name}","file":"{fname}"}}"#
                ));
            }
            std::fs::write(
                dir.path().join("index.json"),
                format!(r#"{{"items":[{}]}}"#, items.join(",")),
            )
            .map_err(|e| format!("write index.json: {e}"))?;

            let mut app = App::new(Store::default(), None, None);
            app.backdrop = BackdropState::new(dir.path().to_path_buf(), None);
            app.backdrop.filter = Some(BackdropCategory::Custom);

            let mut t = 0.0;
            for (step_idx, &target_i) in del_order.iter().enumerate() {
                t += 0.1;
                let out = run_frame(&ctx, t, |ui| {
                    ui.set_max_width(520.0);
                    app.settings_backdrop_card(ui);
                });
                let update = out.platform_output.accesskit_update.expect("accesskit");
                let tile_bounds = update
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.label() == Some(names[target_i].as_str())
                            && n.role() == egui::accesskit::Role::Button
                    })
                    .and_then(|(_, n)| n.bounds())
                    .ok_or_else(|| format!("tile {} not found", names[target_i]))?;
                let x_pos = egui::pos2(
                    (tile_bounds.x1 - 15.0) as f32,
                    (tile_bounds.y0 + 15.0) as f32,
                );
                t += 0.1;
                click_at(&ctx, x_pos, t, |ui| {
                    ui.set_max_width(520.0);
                    app.settings_backdrop_card(ui);
                });

                let remaining = *count - step_idx - 1;
                if app.backdrop.user_wallpapers().len() != remaining {
                    return Err(format!(
                        "expected {remaining} custom wallpapers, got {}",
                        app.backdrop.user_wallpapers().len()
                    ));
                }
                if remaining > 0 {
                    if app.backdrop.filter != Some(BackdropCategory::Custom) {
                        return Err(
                            "filter reset prematurely while custom wallpapers still exist".into(),
                        );
                    }
                } else {
                    if app.backdrop.filter.is_some() {
                        return Err(format!(
                            "filter stayed {:?} after deleting last custom wallpaper",
                            app.backdrop.filter
                        ));
                    }
                    t += 0.1;
                    let after = run_frame(&ctx, t, |ui| {
                        ui.set_max_width(520.0);
                        app.settings_backdrop_card(ui);
                    });
                    let first_builtin = crate::backdrop::catalog::BUILTINS[0].name;
                    let has_builtin = after
                        .platform_output
                        .accesskit_update
                        .expect("accesskit")
                        .nodes
                        .iter()
                        .any(|(_, n)| {
                            n.label() == Some(first_builtin)
                                && n.role() == egui::accesskit::Role::Button
                        });
                    if !has_builtin {
                        return Err("built-in wallpapers did not reappear after deleting last custom wallpaper".into());
                    }
                }
            }

            // Se filter ficou preso em Custom sem nenhum custom wallpaper, settings_backdrop_card também corrige.
            if *orphan_filter_check {
                app.backdrop.filter = Some(BackdropCategory::Custom);
                t += 0.1;
                let out = run_frame(&ctx, t, |ui| {
                    ui.set_max_width(520.0);
                    app.settings_backdrop_card(ui);
                });
                if app.backdrop.filter.is_some() {
                    return Err(
                        "stale Custom filter was not cleared by settings_backdrop_card".into(),
                    );
                }
                let first_builtin = crate::backdrop::catalog::BUILTINS[0].name;
                let has_builtin = out
                    .platform_output
                    .accesskit_update
                    .expect("accesskit")
                    .nodes
                    .iter()
                    .any(|(_, n)| {
                        n.label() == Some(first_builtin)
                            && n.role() == egui::accesskit::Role::Button
                    });
                if !has_builtin {
                    return Err("builtins missing after stale Custom filter reset".into());
                }
            }

            Ok(())
        },
    );
}

#[test]
fn prop_r2_z6_2_sidebar_project_menu_move_preserves_visual_order_before_manual() {
    crate::prop_harness::check_no_shrink(
        "prop_r2_z6_2_menu_move",
        32,
        |r| {
            let n = r.range(2, 6);
            let sort = *r.pick(&[store::SortOrder::Alphabetical, store::SortOrder::Recent]);
            let perm = r.permutation(n);
            let target_pos = r.usize(n);
            let move_up = r.bool();
            let times: Vec<u64> = (0..n).map(|i| 500 + i as u64 * 100).collect();
            (n, sort, perm, target_pos, move_up, times)
        },
        |(n, sort, perm, target_pos, move_up, times)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let mut app = App::new(Store::default(), None, None);
            let names = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta"];
            for (i, &name_idx) in perm.iter().enumerate().take(*n) {
                app.store.add_project(
                    names[name_idx],
                    PathBuf::from(format!("/tmp/menu-{i}")),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                app.store.projects[i].created_ms = times[name_idx];
            }
            app.store.settings.sort = *sort;

            let vis_order = app.store.sorted_project_order();
            let vis_ids: Vec<u64> = vis_order
                .iter()
                .map(|&idx| app.store.projects[idx].id)
                .collect();
            let target_id = vis_ids[*target_pos];
            let proj = app.store.project(target_id).unwrap().clone();

            let label = if *move_up {
                "Mover para cima"
            } else {
                "Mover para baixo"
            };
            let out = run_frame(&ctx, 0.0, |ui| app.project_menu(ui, &proj));
            let b = out
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.label() == Some(label)
                        && matches!(
                            n.role(),
                            egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                        )
                })
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| format!("button {label:?} not found"))?;
            let pos = egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32);
            click_at(&ctx, pos, 0.1, |ui| app.project_menu(ui, &proj));

            if app.store.settings.sort != store::SortOrder::Manual {
                return Err("sort order did not switch to Manual".into());
            }
            let mut oracle = vis_ids;
            let new_pos = if *move_up {
                target_pos.saturating_sub(1)
            } else {
                (*target_pos + 1).min(*n - 1)
            };
            oracle.swap(*target_pos, new_pos);

            let actual: Vec<u64> = app.store.projects.iter().map(|p| p.id).collect();
            if actual != oracle {
                return Err(format!(
                    "menu move mismatch (sort={sort:?}, move_up={move_up}): got {actual:?}, expected {oracle:?}"
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r2_z6_3_edit_project_syncs_and_clears_provider_with_model_across_actions() {
    use slim_tui::api::LoginProvider;

    let find_btn = |out: &egui::FullOutput, prefix: &str| -> Result<egui::Pos2, String> {
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| {
                matches!(
                    n.role(),
                    egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                ) && n.label().is_some_and(|l| l.starts_with(prefix))
            })
            .and_then(|(_, n)| n.bounds())
            .ok_or_else(|| format!("button {prefix:?} not found"))?;
        Ok(egui::pos2(
            ((b.x0 + b.x1) * 0.5) as f32,
            ((b.y0 + b.y1) * 0.5) as f32,
        ))
    };

    crate::prop_harness::check_no_shrink(
        "prop_r2_z6_3_edit_project_provider",
        12,
        |r| {
            let active = *r.pick(&[LoginProvider::OpenAiCodex, LoginProvider::Anthropic]);
            let initial_prov = *r.pick(&["anthropic", "openai-codex", ""]);
            let action = r.usize(3); // 0: pick catalog model, 1: pick Modelo padrão, 2: clear/non-native
            let non_native = r.bool();
            let model_pick_seed = r.usize(16);
            (active, initial_prov, action, non_native, model_pick_seed)
        },
        |(active, initial_prov, action, non_native, model_pick_seed)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r2-z6-3");
            let mut app = App::new(Store::default(), None, None);
            app.accounts.connected[crate::accounts::index(LoginProvider::Anthropic)] = true;
            app.accounts.connected[crate::accounts::index(LoginProvider::OpenAiCodex)] = true;
            app.accounts.active = Some(*active);

            let pid = app.store.add_project(
                "P",
                dir.path().to_path_buf(),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let sid = app.store.add_session(pid);
            if let Some(pr) = app.store.project_mut(pid) {
                pr.provider = (*initial_prov).into();
                pr.model = if initial_prov.is_empty() {
                    String::new()
                } else {
                    "stale-initial-model".into()
                };
            }

            let catalog = app
                .accounts
                .catalog(*active)
                .ok_or_else(|| "missing catalog".to_string())?;
            let chosen = catalog.models[*model_pick_seed % catalog.models.len()].clone();
            let chosen_label = if chosen.name.is_empty() {
                chosen.id.as_str()
            } else {
                chosen.name.as_str()
            };

            let proj = app.store.project(pid).unwrap().clone();
            app.edit_project(&proj);
            let mut t = 0.0;
            let _ = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
            t += 0.4;
            let out = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));

            match action {
                0 => {
                    let choose_pos = find_btn(&out, "Escolher")?;
                    t += 0.1;
                    click_at(&ctx, choose_pos, t, |ui| app.dialogs(ui.ctx()));
                    t += 0.1;
                    let out_m = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                    let model_pos = find_btn(&out_m, chosen_label)?;
                    t += 0.1;
                    click_at(&ctx, model_pos, t, |ui| app.dialogs(ui.ctx()));
                    t += 0.1;
                    let out_s = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                    let save_pos = find_btn(&out_s, "Salvar")?;
                    t += 0.1;
                    click_at(&ctx, save_pos, t, |ui| app.dialogs(ui.ctx()));

                    let pr = app.store.project(pid).unwrap();
                    let expected_key = crate::accounts::meta(*active).store_key;
                    if pr.model != chosen.id || pr.provider != expected_key {
                        return Err(format!(
                            "picked model mismatch: model={} (exp {}), provider={} (exp {expected_key})",
                            pr.model, chosen.id, pr.provider
                        ));
                    }
                    let req = app
                        .run_request(sid, "oi".into())
                        .ok_or_else(|| "run_request returned None".to_string())?;
                    if req.provider != expected_key {
                        return Err(format!(
                            "run_request.provider={} != {expected_key}",
                            req.provider
                        ));
                    }
                }
                1 => {
                    let choose_pos = find_btn(&out, "Escolher")?;
                    t += 0.1;
                    click_at(&ctx, choose_pos, t, |ui| app.dialogs(ui.ctx()));
                    t += 0.1;
                    let out_m = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                    let def_pos = find_btn(&out_m, "Modelo padrão")?;
                    t += 0.1;
                    click_at(&ctx, def_pos, t, |ui| app.dialogs(ui.ctx()));
                    t += 0.1;
                    let out_s = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                    let save_pos = find_btn(&out_s, "Salvar")?;
                    t += 0.1;
                    click_at(&ctx, save_pos, t, |ui| app.dialogs(ui.ctx()));

                    let pr = app.store.project(pid).unwrap();
                    if !pr.model.is_empty() || !pr.provider.is_empty() {
                        return Err(format!(
                            "default row did not clear model/provider: model={:?} provider={:?}",
                            pr.model, pr.provider
                        ));
                    }
                }
                _ => {
                    if let Some(Dialog::EditProject { model, agent, .. }) = app.dlg.dialog.as_mut()
                    {
                        if *non_native {
                            *agent = AgentKind::Mock;
                        } else {
                            model.clear();
                        }
                    }
                    t += 0.1;
                    let out_s = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                    let save_pos = find_btn(&out_s, "Salvar")?;
                    t += 0.1;
                    click_at(&ctx, save_pos, t, |ui| app.dialogs(ui.ctx()));

                    let pr = app.store.project(pid).unwrap();
                    if !pr.provider.is_empty() {
                        return Err(format!(
                            "expected empty provider when model cleared or non-native={non_native}, got {:?}",
                            pr.provider
                        ));
                    }
                }
            }

            Ok(())
        },
    );
}

#[test]
fn prop_r2_z6_4_composer_one_line_chips_never_overlap_text_edit() {
    use slim_tui::api::LoginProvider;

    crate::prop_harness::check_no_shrink(
        "prop_r2_z6_4_composer_chips",
        32,
        |r| {
            let name_len = r.range(8, 42);
            let mut model_name = format!("Model_{}", r.ident(8));
            while model_name.len() < name_len {
                model_name.push('X');
            }
            model_name.truncate(name_len);
            let autonomy = *r.pick(&[
                Autonomy::ReadOnly,
                Autonomy::Edit,
                Autonomy::Full,
                Autonomy::Plan,
                Autonomy::Code,
            ]);
            let effort = *r.pick(&["low", "medium", "high", "xhigh"]);
            let width = r.range(360, 1100) as f32;
            let text_len = r.range(0, 40);
            (model_name, autonomy, effort, width, text_len)
        },
        |(model_name, autonomy, effort, width, text_len)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let mut app = App::new(Store::default(), None, None);
            app.accounts.connected[crate::accounts::index(LoginProvider::OpenAiCodex)] = true;
            app.accounts.active = Some(LoginProvider::OpenAiCodex);
            app.accounts.catalogs[crate::accounts::index(LoginProvider::OpenAiCodex)] =
                Some(crate::accounts::Catalog {
                    models: vec![crate::accounts::Model {
                        id: "prop-model-id".into(),
                        name: model_name.clone(),
                        context_tokens: 200_000,
                        efforts: vec!["low", "medium", "high", "xhigh"],
                    }],
                    source: crate::accounts::Source::Live,
                });
            let pid = app
                .store
                .add_project("P", std::env::temp_dir(), AgentKind::Slim, *autonomy);
            if let Some(pr) = app.store.project_mut(pid) {
                pr.provider = "openai-codex".into();
                pr.model = "prop-model-id".into();
                pr.effort = (*effort).into();
            }
            let sid = app.store.add_session(pid);
            app.store.selected_session = Some(sid);
            app.comp.skills_index = Some((
                std::env::temp_dir(),
                Instant::now(),
                std::sync::Arc::new(Vec::new()),
            ));
            app.composer = "w".repeat(*text_len);

            let out = run_frame(&ctx, 0.0, |ui| {
                ui.set_max_width(*width);
                app.composer_box(ui, Some(sid));
            });
            let update = out.platform_output.accesskit_update.expect("accesskit");
            let edit_bounds = update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == egui::accesskit::Role::MultilineTextInput)
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| "MultilineTextInput missing".to_string())?;
            let mode_prefix = autonomy.shown_for(AgentKind::Slim).short();
            let mode_bounds = update
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.role() == egui::accesskit::Role::Button
                        && n.label().is_some_and(|l| l.starts_with(mode_prefix))
                })
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| format!("mode chip {mode_prefix:?} missing"))?;

            let stacked = mode_bounds.y0 >= edit_bounds.y1 - 1.0;
            let side_by_side = edit_bounds.x1 <= mode_bounds.x0 + 0.5;
            if !stacked && !side_by_side {
                return Err(format!(
                    "overlap at width={width}, model_len={}: edit={edit_bounds:?}, mode={mode_bounds:?}",
                    model_name.len()
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r3_z6_1_backdrop_preview_scrim_follows_settings_backdrop_tab_across_transitions() {
    fn scrim_alpha(out: &egui::FullOutput, rect: egui::Rect) -> Option<u8> {
        fn find(shape: &egui::Shape, rect: egui::Rect) -> Option<u8> {
            match shape {
                egui::Shape::Rect(r)
                    if r.rect == rect
                        && r.fill.r() == 0
                        && r.fill.g() == 0
                        && r.fill.b() == 0
                        && r.fill.a() > 0 =>
                {
                    Some(r.fill.a())
                }
                egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| find(s, rect)),
                _ => None,
            }
        }
        out.shapes.iter().rev().find_map(|cs| find(&cs.shape, rect))
    }

    let ctx = headless();

    let seq = std::cell::Cell::new(0usize);
    crate::prop_harness::check_no_shrink(
        "prop_r3_z6_1_preview_scrim",
        8,
        |r| {
            let idx = seq.get();
            seq.set(idx + 1);
            let dark = if idx < 2 { idx == 1 } else { r.bool() };
            // 0: Settings(General), 1: Settings(Backdrop), 2: Settings(Providers), 3: CommandPalette
            let seq = r.vec_of(3, 6, |rng| rng.usize(4) as u8);
            (dark, seq)
        },
        |(dark, seq)| {
            let mut st = Store::default();
            st.settings.theme = if *dark {
                ThemePref::Dark
            } else {
                ThemePref::Light
            };
            let mut app = App::new(st, None, None);
            let mut t = 0.0;
            let expected_normal = if *dark { 160i16 } else { 96i16 };
            let expected_soft = if *dark { 92i16 } else { 52i16 };

            for &step_kind in seq {
                let want_preview = match step_kind {
                    0 => {
                        app.open_settings();
                        app.dlg.settings_tab = SettingsTab::General;
                        false
                    }
                    1 => {
                        app.open_settings();
                        app.dlg.settings_tab = SettingsTab::Backdrop;
                        true
                    }
                    2 => {
                        app.open_settings();
                        app.dlg.settings_tab = SettingsTab::Providers;
                        false
                    }
                    _ => {
                        app.dlg.dialog = Some(Dialog::CommandPalette {
                            query: String::new(),
                            focus: false,
                        });
                        false
                    }
                };
                t += 0.05;
                let _ = run_frame(&ctx, t, |ui| app.frame(ui));
                t += theme::MOTION_MOVE as f64 + 0.25;
                let out = run_frame(&ctx, t, |ui| app.frame(ui));
                let rect = ctx.content_rect();
                if app.backdrop.preview_active != want_preview {
                    return Err(format!(
                        "preview_active={} != want_preview={want_preview} (step_kind={step_kind})",
                        app.backdrop.preview_active
                    ));
                }
                let alpha = scrim_alpha(&out, rect)
                    .ok_or_else(|| "missing scrim alpha".to_string())?
                    as i16;
                let target = if want_preview {
                    expected_soft
                } else {
                    expected_normal
                };
                if (alpha - target).abs() > 2 {
                    return Err(format!(
                        "unexpected scrim alpha={alpha} (expected ~{target}, dark={dark}, want_preview={want_preview})"
                    ));
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r3_z6_2_picking_default_model_row_resolves_default_model_for_effort_and_context() {
    use slim_tui::api::LoginProvider as L;

    crate::prop_harness::check_no_shrink(
        "prop_r3_z6_2_default_model_row",
        16,
        |r| {
            let def_idx = r.usize(3);
            let init_idx = (def_idx + 1 + r.usize(2)) % 3;
            let init_effort = *r.pick(&["low", "medium", "high", "max", "xhigh"]);
            let def_efforts: Vec<&'static str> = match def_idx {
                0 => vec!["low", "medium", "high"],
                1 => vec!["low", "medium", "high", "max"],
                _ => vec!["medium", "high"],
            };
            let ctx_tokens = [200_000u64, 1_000_000, 200_000];
            let init_ctx = r.range(10_000, 120_000) as u64;
            (
                def_idx,
                init_idx,
                init_effort,
                def_efforts,
                ctx_tokens,
                init_ctx,
            )
        },
        |(def_idx, init_idx, init_effort, def_efforts, ctx_tokens, init_ctx)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let model_ids = ["claude-opus-4-5", "claude-sonnet-4-6", "claude-haiku-4-5"];
            let model_names = ["Claude Opus 4.5", "Claude Sonnet 4.6", "Claude Haiku 4.5"];

            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                PathBuf::from("/tmp/proj"),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            st.selected_session = Some(sid);
            if let Some(pr) = st.project_mut(pid) {
                pr.provider = crate::accounts::meta(L::Anthropic).store_key.to_string();
                pr.model = model_ids[*init_idx].into();
                pr.effort = (*init_effort).into();
            }
            if let Some(s) = st.session_mut(sid) {
                s.context = (*init_ctx, ctx_tokens[*init_idx]);
            }

            let mut app = App::new(st, None, None);
            app.accounts = crate::accounts::Accounts::demo("");
            app.accounts.active = Some(L::Anthropic);
            app.accounts.default_model = Some(model_ids[*def_idx].into());
            let mut models = Vec::new();
            for i in 0..3 {
                models.push(crate::accounts::Model {
                    id: model_ids[i].into(),
                    name: model_names[i].into(),
                    context_tokens: ctx_tokens[i],
                    efforts: if i == *def_idx {
                        def_efforts.clone()
                    } else {
                        vec!["low", "medium", "high", "max"]
                    },
                });
            }
            app.accounts.catalogs[crate::accounts::index(L::Anthropic)] =
                Some(crate::accounts::Catalog {
                    models,
                    source: crate::accounts::Source::Live,
                });

            let _ = run_frame(&ctx, 0.0, |ui| app.model_chip(ui, pid));
            let out = run_frame(&ctx, 0.05, |ui| app.model_chip(ui, pid));
            let chip_b = out
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .iter()
                .find(|(_, n)| n.role() == egui::accesskit::Role::Button)
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| "model_chip button not found".to_string())?;
            let chip_pos = egui::pos2(
                ((chip_b.x0 + chip_b.x1) * 0.5) as f32,
                ((chip_b.y0 + chip_b.y1) * 0.5) as f32,
            );
            click_at(&ctx, chip_pos, 0.1, |ui| app.model_chip(ui, pid));

            let out2 = run_frame(&ctx, 0.15, |ui| app.model_chip(ui, pid));
            let row_b = out2
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .iter()
                .find(|(_, n)| {
                    matches!(
                        n.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                    ) && n
                        .label()
                        .is_some_and(|l| l.starts_with(model_names[*def_idx]))
                })
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| format!("default row {} not found", model_names[*def_idx]))?;
            let row_pos = egui::pos2(
                ((row_b.x0 + row_b.x1) * 0.5) as f32,
                ((row_b.y0 + row_b.y1) * 0.5) as f32,
            );
            click_at(&ctx, row_pos, 0.2, |ui| app.model_chip(ui, pid));

            let pr = app.store.project(pid).unwrap();
            if !pr.model.is_empty() {
                return Err(format!(
                    "expected empty pr.model for default row, got {:?}",
                    pr.model
                ));
            }
            let new_levels =
                app.effort_levels_for(AgentKind::Slim, Some(L::Anthropic), model_ids[*def_idx]);
            let new_def = app.default_effort_for(Some(L::Anthropic), model_ids[*def_idx]);
            let expected_effort =
                crate::app::effort_for_new_model(init_effort, &new_levels, new_def);
            if pr.effort != expected_effort {
                return Err(format!(
                    "effort mismatch for default_model {}: got {:?}, expected {:?}",
                    model_ids[*def_idx], pr.effort, expected_effort
                ));
            }
            let got_ctx = app.store.session(sid).unwrap().context.1;
            if got_ctx != ctx_tokens[*def_idx] {
                return Err(format!(
                    "context window mismatch: got {got_ctx}, expected {}",
                    ctx_tokens[*def_idx]
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r4_z6_1_early_return_commands_preserve_queue_held_and_waiting_held_label() {
    const EARLY_CMDS: [&str; 6] = [
        "/help",
        "/jobs",
        "/mode plan",
        "/subagents",
        "!ls",
        "/compact",
    ];

    crate::prop_harness::check_no_shrink(
        "prop_r4_z6_1_early_cmd_queue",
        32,
        |r| {
            let held_cmd =
                (*r.pick(&["/subagents checar", "primeira tarefa", "analisar modulo"])).to_string();
            let queued_items = r.vec_of(0, 3, |rng| format!("follow_{}", rng.ident(5)));
            let cmd_seq = r.vec_of(2, 6, |rng| (*rng.pick(&EARLY_CMDS)).to_string());
            let push_jobs_count = r.range(1, 3);
            let normal_followup = format!("normal_{}", r.ident(5));
            (
                held_cmd,
                queued_items,
                cmd_seq,
                push_jobs_count,
                normal_followup,
            )
        },
        |(held_cmd, queued_items, cmd_seq, push_jobs_count, normal_followup)| {
            // Caso A: queue_held sem waiting_held — comandos com retorno antecipado nunca soltam queue_held.
            let (mut app, sid, dir) = mock_app("prop-r4-z6-1-a");
            app.store.selected_session = Some(sid);
            if !queued_items.is_empty() {
                app.queued.insert(sid, queued_items.clone());
            }
            app.queue_held.insert(sid);

            for cmd in cmd_seq {
                app.composer = cmd.clone();
                app.submit_composer();
                app.pump();
                app.send_queued();
                if !app.queue_held.contains(&sid)
                    || app.queued.get(&sid).map(Vec::as_slice).unwrap_or(&[])
                        != queued_items.as_slice()
                    || app.busy(sid)
                {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(format!(
                        "early command {cmd:?} bypassed queue_held or mutated queue"
                    ));
                }
            }

            // Mensagem normal inicia turno, libera queue_held e drena a fila.
            app.composer = normal_followup.clone();
            app.submit_composer();
            if app.queue_held.contains(&sid) {
                let _ = std::fs::remove_dir_all(&dir);
                return Err("normal prompt failed to release queue_held".into());
            }
            let t0 = Instant::now();
            while (app.busy(sid) || !app.closing.is_empty() || app.queued.contains_key(&sid))
                && t0.elapsed() < Duration::from_secs(10)
            {
                app.pump();
                app.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            if app.queued.contains_key(&sid) {
                let _ = std::fs::remove_dir_all(&dir);
                return Err("queued items did not drain after normal prompt".into());
            }
            let _ = std::fs::remove_dir_all(&dir);

            // Caso B: waiting_held restaurado mantém rótulo capturado contra push_command posterior e comandos no composer.
            let (mut app2, sid2, dir2) = mock_app("prop-r4-z6-1-b");
            app2.closing.insert(
                sid2,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            app2.send(sid2, held_cmd.clone());
            app2.enqueue(sid2, "depois".into());
            app2.sync_saved_queues();
            if let Some((h, _)) = app2.closing.remove(&sid2) {
                h.stop();
            }
            let saved: Store =
                serde_json::from_str(&serde_json::to_string(&app2.store).unwrap()).unwrap();
            let mut reopened = App::new(saved, None, None);
            reopened.store.selected_session = Some(sid2);
            for _ in 0..*push_jobs_count {
                reopened.push_command(sid2, "/jobs".into());
            }

            let chip = reopened
                .queue_chip(sid2)
                .ok_or_else(|| "missing queue_chip for waiting_held".to_string())?;
            let expected_snip = agent::clip(held_cmd.trim(), 24);
            if !chip.text.contains(&expected_snip) || chip.text.contains("/jobs") {
                let _ = std::fs::remove_dir_all(&dir2);
                return Err(format!(
                    "queue_chip label corrupted: {:?} (expected {expected_snip:?})",
                    chip.text
                ));
            }

            for cmd in cmd_seq {
                reopened.composer = cmd.clone();
                reopened.submit_composer();
                reopened.pump();
                reopened.send_queued();
                if !reopened.waiting_held.contains_key(&sid2)
                    || !reopened.queue_held.contains(&sid2)
                    || reopened.queued.get(&sid2).map(Vec::as_slice)
                        != Some(["depois".to_string()].as_slice())
                {
                    let _ = std::fs::remove_dir_all(&dir2);
                    return Err(format!("command {cmd:?} disturbed waiting_held or queued"));
                }
            }
            let _ = std::fs::remove_dir_all(&dir2);
            Ok(())
        },
    );
}

#[test]
fn prop_r4_z6_2_rewind_turn_dialog_clears_waiting_queued_and_queue_held() {
    use slim_core::session::{
        DurableRecord, DurableRepo, DurableSessionHeader, Effect, JsonlRepo, ManualExecutor,
        ManualRunSpec, ProviderResponse, drive_manual, list_turns,
    };

    struct Answer;
    impl ManualExecutor for Answer {
        type Error = &'static str;
        fn execute(&mut self, effect: &Effect) -> Result<ProviderResponse, Self::Error> {
            let Effect::ProviderRequest { id, .. } = effect;
            Ok(ProviderResponse::new(format!("answer {id:?}"), None))
        }
    }

    crate::prop_harness::check_no_shrink(
        "prop_r4_z6_2_rewind_clears_queues",
        12,
        |r| {
            let n_turns = r.range(2, 4);
            let rewind_idx = r.usize(n_turns);
            let queued_items = r.vec_of(1, 3, |rng| format!("queued_{}", rng.ident(5)));
            let with_waiting_held = r.bool();
            let with_queue_held = r.bool();
            (
                n_turns,
                rewind_idx,
                queued_items,
                with_waiting_held,
                with_queue_held,
            )
        },
        |(n_turns, rewind_idx, queued_items, with_waiting_held, with_queue_held)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r4-z6-2");
            let sessions_dir = dir.path().join(".slim").join("sessions");
            std::fs::create_dir_all(&sessions_dir).unwrap();
            let sess_path = sessions_dir.join("sess-1.jsonl");
            let hdr =
                DurableSessionHeader::new("sess-1", "1", dir.path().to_string_lossy(), None, None);
            let mut repo = JsonlRepo::create(&sess_path, hdr).unwrap();
            let mut exec = Answer;
            let mut prompts = Vec::with_capacity(*n_turns);
            for i in 0..*n_turns {
                let prompt = format!("turno {}", i + 1);
                let first_seq = repo.next_seq().unwrap();
                let op = format!("resume-sess-1-{first_seq}");
                let mut spec = ManualRunSpec::new(
                    op.clone(),
                    format!("{op}-attempt"),
                    format!("{op}-input"),
                    format!("{op}-assistant"),
                    &prompt,
                    first_seq,
                );
                if let Some(parent) = repo.records().iter().rev().find_map(|r| match r {
                    DurableRecord::Entry { entry, .. } => Some(entry.entry_id.clone()),
                    _ => None,
                }) {
                    spec = spec.with_parent_entry_id(parent);
                }
                let _ = drive_manual(&mut repo, &mut exec, spec);
                prompts.push(prompt);
            }
            let turns = list_turns(&sess_path).unwrap();
            if turns.len() != *n_turns {
                return Err(format!("expected {n_turns} turns, got {}", turns.len()));
            }

            let mut st = Store::default();
            let pid = st.add_project(
                "p",
                dir.path().to_path_buf(),
                AgentKind::Slim,
                Autonomy::Edit,
            );
            let sid = st.add_session(pid);
            st.selected_session = Some(sid);
            {
                let s = st.session_mut(sid).unwrap();
                s.agent_session = Some("sess-1".into());
                s.agent_session_kind = Some(AgentKind::Slim);
                for (i, p) in prompts.iter().enumerate() {
                    s.messages.push(Msg::User {
                        text: p.clone(),
                        at_ms: i as u64 + 1,
                        model: String::new(),
                    });
                    s.messages.push(Msg::Assistant {
                        text: format!("resp {}", i + 1),
                    });
                }
                s.queued = queued_items.clone();
                if *with_waiting_held {
                    s.waiting = Some("stale-held".into());
                }
            }

            let mut app = App::new(st, None, None);
            app.queued.insert(sid, queued_items.clone());
            if *with_waiting_held {
                app.waiting_held.insert(sid, "stale-held".into());
                app.waiting_held_labels.insert(sid, "stale-held".into());
            }
            if *with_queue_held || *with_waiting_held {
                app.queue_held.insert(sid);
            }

            let msg_idx = *rewind_idx * 2;
            let expected_prompt = prompts[*rewind_idx].clone();
            app.dlg.dialog = Some(Dialog::RewindTurn {
                sid,
                msg_idx,
                first_seq: turns[*rewind_idx].first_seq,
                prompt: expected_prompt.clone(),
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
                .find(|(_, n)| {
                    n.label() == Some("Voltar") && n.role() == egui::accesskit::Role::Button
                })
                .and_then(|(_, n)| n.bounds())
                .ok_or_else(|| "button Voltar not found".to_string())?;
            let pos = egui::pos2(
                ((btn.x0 + btn.x1) * 0.5) as f32,
                ((btn.y0 + btn.y1) * 0.5) as f32,
            );
            click_at(&ctx, pos, 0.6, |ui| app.dialogs(ui.ctx()));

            let s = app.store.session(sid).unwrap();
            if app.dlg.dialog.is_some()
                || app.waiting.contains_key(&sid)
                || app.waiting_held.contains_key(&sid)
                || app.waiting_held_labels.contains_key(&sid)
                || app.queued.contains_key(&sid)
                || app.queue_held.contains(&sid)
                || s.waiting.is_some()
                || !s.queued.is_empty()
                || app.queue_chip(sid).is_some()
                || app.composer != expected_prompt
                || s.messages.len() != msg_idx
            {
                return Err(format!(
                    "rewind left stale state: dlg={:?} waiting={} held={} labels={} queued={} qheld={} s.waiting={:?} s.queued={:?} composer={:?} msgs={}",
                    app.dlg.dialog.is_some(),
                    app.waiting.contains_key(&sid),
                    app.waiting_held.contains_key(&sid),
                    app.waiting_held_labels.contains_key(&sid),
                    app.queued.contains_key(&sid),
                    app.queue_held.contains(&sid),
                    s.waiting,
                    s.queued,
                    app.composer,
                    s.messages.len(),
                ));
            }
            app.send_queued();
            if app.busy(sid) {
                return Err("send_queued started a turn after rewind".into());
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r6_z6_1_composer_running_paths_preserve_waiting_held_queue_held_and_drafts() {
    let ctx = headless();

    crate::prop_harness::check_no_shrink(
        "prop_r6_z6_1_running_composer",
        32,
        |r| {
            let held_text = format!("pausada_{}", r.ident(5));
            let draft = format!("rascunho_{}", r.ident(6));
            let with_attachment = r.bool();
            let awaits_sub = r.bool();
            let path_kind = r.usize(4); // 0: Enter, 1: Alt+Enter, 2: cmd_while_running, 3: Enter with command
            let cmd = *r.pick(&["!& echo 1", "/jobs"]);
            (
                held_text,
                draft,
                with_attachment,
                awaits_sub,
                path_kind,
                cmd,
            )
        },
        |(held_text, draft, with_attachment, awaits_sub, path_kind, cmd)| {
            let (mut app, sid, dir) = mock_app("prop-r6-z6-1");
            app.store.selected_session = Some(sid);
            app.comp.skills_index =
                Some((dir.clone(), Instant::now(), std::sync::Arc::new(Vec::new())));

            app.waiting_held.insert(sid, held_text.clone());
            app.waiting_held_labels.insert(sid, held_text.clone());
            app.queue_held.insert(sid);
            let (h, _tx, steers) = crate::slim::scripted_run_with_steers();
            app.runs.insert(sid, h);

            if *awaits_sub {
                app.store
                    .session_mut(sid)
                    .unwrap()
                    .messages
                    .push(Msg::Tool {
                        id: "sub-1".into(),
                        name: "subagent".into(),
                        input: "{}".into(),
                        output: None,
                        is_error: false,
                        started_ms: 1,
                        ended_ms: 0,
                    });
            }

            let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
                ui.memory_mut(|m| m.request_focus(composer_id()));
                app.composer_box(ui, Some(sid));
            });
            out.textures_delta.clear();

            let expected_draft = if *path_kind == 3 {
                (*cmd).to_string()
            } else {
                draft.clone()
            };
            let expected_attachments = if *with_attachment {
                vec!["anexo.txt".to_string()]
            } else {
                Vec::new()
            };
            app.composer = expected_draft.clone();
            app.comp.attachments = expected_attachments.clone();
            app.toasts.clear();

            let key_ev = |key: Key, modifiers: egui::Modifiers| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };

            match path_kind {
                0 => {
                    let mut out = ctx.run_ui(
                        input(0.05, vec![key_ev(Key::Enter, egui::Modifiers::NONE)]),
                        |ui| app.composer_box(ui, Some(sid)),
                    );
                    out.textures_delta.clear();
                }
                1 => {
                    let mut out = ctx.run_ui(
                        input(0.05, vec![key_ev(Key::Enter, egui::Modifiers::ALT)]),
                        |ui| app.composer_box(ui, Some(sid)),
                    );
                    out.textures_delta.clear();
                }
                2 => {
                    if app.command_while_running(sid, cmd) != Some(false) {
                        if let Some(h) = app.runs.remove(&sid) {
                            h.stop();
                        }
                        let _ = std::fs::remove_dir_all(&dir);
                        return Err(format!(
                            "command_while_running({cmd:?}) did not return Some(false)"
                        ));
                    }
                }
                _ => {
                    let mut out = ctx.run_ui(
                        input(0.05, vec![key_ev(Key::Enter, egui::Modifiers::NONE)]),
                        |ui| app.composer_box(ui, Some(sid)),
                    );
                    out.textures_delta.clear();
                }
            }

            let has_user_msg = app
                .store
                .session(sid)
                .unwrap()
                .messages
                .iter()
                .any(|m| matches!(m, Msg::User { .. }));
            let has_toast = app.toasts.iter().any(|t| t.msg.contains("fila pausada"));
            let ok = app.composer == expected_draft
                && app.comp.attachments == expected_attachments
                && app.waiting_held.get(&sid) == Some(held_text)
                && app.queue_held.contains(&sid)
                && !app.queued.contains_key(&sid)
                && steers().is_empty()
                && !has_user_msg
                && has_toast;

            if let Some(h) = app.runs.remove(&sid) {
                h.stop();
            }
            let _ = std::fs::remove_dir_all(&dir);
            if !ok {
                return Err(format!(
                    "running composer bypassed waiting_held (path={path_kind}, awaits_sub={awaits_sub}): toast={has_toast} user={has_user_msg}"
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r6_z6_2_context_notice_resumir_enqueues_compact_when_closing_or_waiting() {
    crate::prop_harness::check_no_shrink(
        "prop_r6_z6_2_context_resumir",
        32,
        |r| {
            let with_waiting = r.bool();
            let waiting_msg = format!("proxima_{}", r.ident(5));
            let ctx_used = r.range(165_000, 195_000) as u64;
            let pre_queued = r.vec_of(0, 2, |rng| format!("prev_{}", rng.ident(4)));
            (with_waiting, waiting_msg, ctx_used, pre_queued)
        },
        |(with_waiting, waiting_msg, ctx_used, pre_queued)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
            {
                let s = app.store.session_mut(sid).unwrap();
                s.agent_session = Some("slim-closing-prop".into());
                s.agent_session_kind = Some(AgentKind::Slim);
                s.context = (*ctx_used, 200_000);
            }
            app.closing.insert(
                sid,
                (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
            );
            if *with_waiting {
                app.waiting.insert(sid, waiting_msg.clone());
            }
            if !pre_queued.is_empty() {
                app.queued.insert(sid, pre_queued.clone());
            }

            let _ = run_frame(&ctx, 0.0, |ui| app.context_notice(ui, sid));
            let out = run_frame(&ctx, 0.5, |ui| app.context_notice(ui, sid));
            let bounds = out
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some("Resumir") && node.role() == egui::accesskit::Role::Button
                })
                .and_then(|(_, node)| node.bounds())
                .ok_or_else(|| "Resumir button not found".to_string())?;
            let center = egui::pos2(
                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                ((bounds.y0 + bounds.y1) * 0.5) as f32,
            );
            click_at(&ctx, center, 0.6, |ui| app.context_notice(ui, sid));

            let blocked_toast = app
                .toasts
                .iter()
                .any(|t| t.msg.contains("O /compact espera esta execução acabar"));
            let mut expected_queued = pre_queued.clone();
            expected_queued.push("/compact".into());
            let got_queued = app.queued.get(&sid).cloned().unwrap_or_default();
            let waiting_ok = if *with_waiting {
                app.waiting.get(&sid) == Some(waiting_msg)
            } else {
                !app.waiting.contains_key(&sid)
            };
            let msgs_empty = app.store.session(sid).unwrap().messages.is_empty();

            if let Some((h, _)) = app.closing.remove(&sid) {
                h.stop();
            }

            if blocked_toast || got_queued != expected_queued || !waiting_ok || !msgs_empty {
                return Err(format!(
                    "Resumir failed in closing/waiting: blocked={blocked_toast} queued={got_queued:?} exp={expected_queued:?} waiting_ok={waiting_ok} msgs_empty={msgs_empty}"
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r8_z6_1_oversized_foreground_popup_animates_fade_to_full_opacity() {
    crate::prop_harness::check_no_shrink(
        "prop_r8_z6_1_oversized_popup",
        24,
        |r| {
            let zoom = 1.25 + (r.usize(7) as f32) * 0.1;
            let vw = r.range(420, 620) as f32;
            let vh = r.range(300, 380) as f32;
            let hits_count = r.range(14, 20);
            let mid_t = 0.02 + (r.usize(5) as f64) * 0.01;
            (zoom, vw, vh, hits_count, mid_t)
        },
        |(zoom, vw, vh, hits_count, mid_t)| {
            let ctx = headless();
            ctx.set_zoom_factor(*zoom);
            let mut app = App::new(Store::default(), None, None);
            app.store.settings.reduce_motion = false;

            let menu = ComposerMenu::Mention {
                range: 0..3,
                query: "src".into(),
                hits: (0..*hits_count)
                    .map(|i| format!("src/file_{i}.rs"))
                    .collect(),
                loading: false,
            };
            let anchor = egui::Rect::from_min_size(
                egui::pos2(16.0, *vh - 64.0),
                egui::vec2((*vw - 60.0).max(200.0), 48.0),
            );
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(*vw, *vh));

            let run_popup = |app: &mut App, t: f64| {
                let raw = egui::RawInput {
                    screen_rect: Some(viewport),
                    time: Some(t),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    let _ = app.composer_menu_ui(ui.ctx(), anchor, &menu);
                    app.animate_popups(ui.ctx());
                });
                out.textures_delta.clear();
            };

            run_popup(&mut app, 0.0);
            let rect = ctx
                .memory(|m| m.area_rect(ids::composer_menu()))
                .ok_or_else(|| "missing composer_menu area_rect".to_string())?;
            if rect.width() <= viewport.width() * 0.8 && rect.height() <= viewport.height() * 0.8 {
                return Err(format!(
                    "popup not oversized for zoom={zoom}, vp={viewport:?}, rect={rect:?}"
                ));
            }
            if !app.popup_seen.contains_key(&ids::composer_menu()) {
                return Err("oversized foreground popup missing from popup_seen".into());
            }

            run_popup(&mut app, *mid_t);
            let mid_fade = app.popup_layer_fade_id(&ctx, ids::composer_menu());
            if mid_fade <= 0.0 || mid_fade > 1.0 {
                return Err(format!("mid_fade out of (0, 1]: {mid_fade}"));
            }

            run_popup(&mut app, POPUP_ANIM_S + 0.15);
            let final_fade = app.popup_layer_fade_id(&ctx, ids::composer_menu());
            if (final_fade - 1.0).abs() > 1e-4 {
                return Err(format!("oversized popup fade stuck at {final_fade}"));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r8_z6_2_stop_clears_stale_queue_held_and_resumir_steer_unhold_it() {
    crate::prop_harness::check_no_shrink(
        "prop_r8_z6_2_stale_queue_held",
        32,
        |r| {
            let queued_items = r.vec_of(0, 2, |rng| format!("q_{}", rng.ident(4)));
            let with_waiting_held = r.bool();
            let exit_code = *r.pick(&[Some(0), Some(1), None]);
            let also_test_resumir_and_steer = r.bool();
            (
                queued_items,
                with_waiting_held,
                exit_code,
                also_test_resumir_and_steer,
            )
        },
        |(queued_items, with_waiting_held, exit_code, also_test_resumir_and_steer)| {
            let ctx = headless();
            ctx.enable_accesskit();
            // 1. Stop + exit: mantém queue_held se e só se houver queued ou waiting_held.
            let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
            let (h, tx) = crate::slim::scripted_run();
            app.runs.insert(sid, h);
            for item in queued_items {
                app.enqueue(sid, item.clone());
            }
            if *with_waiting_held {
                app.waiting_held.insert(sid, "held".into());
            }
            app.stop(sid);
            if !app.queue_held.contains(&sid) {
                return Err("stop did not initially hold queue".into());
            }
            tx.send(AgentEvent::Exited {
                code: *exit_code,
                stderr_tail: String::new(),
            })
            .unwrap();
            drop(tx);
            let t0 = Instant::now();
            while (app.busy(sid) || !app.closing.is_empty())
                && t0.elapsed() < Duration::from_secs(5)
            {
                app.pump();
                app.send_queued();
                std::thread::sleep(Duration::from_millis(2));
            }
            let should_stay_held = !queued_items.is_empty() || *with_waiting_held;
            if app.queue_held.contains(&sid) != should_stay_held {
                return Err(format!(
                    "queue_held={} != expected {} (queued={}, waiting_held={})",
                    app.queue_held.contains(&sid),
                    should_stay_held,
                    queued_items.len(),
                    with_waiting_held
                ));
            }

            if *also_test_resumir_and_steer {
                // 2. Resumir com queue_held obsoleto libera queue_held e enfileira /compact.
                let (mut app_r, _, sid_r) = app_with(AgentKind::Slim, Autonomy::Edit);
                {
                    let s = app_r.store.session_mut(sid_r).unwrap();
                    s.agent_session = Some("slim-resumir-prop".into());
                    s.agent_session_kind = Some(AgentKind::Slim);
                    s.context = (175_000, 200_000);
                }
                app_r.closing.insert(
                    sid_r,
                    (crate::agent::spawn_silent(1).unwrap(), Some(Instant::now())),
                );
                app_r.queue_held.insert(sid_r);

                let _ = run_frame(&ctx, 0.0, |ui| app_r.context_notice(ui, sid_r));
                let out = run_frame(&ctx, 0.4, |ui| app_r.context_notice(ui, sid_r));
                let bounds = out
                    .platform_output
                    .accesskit_update
                    .expect("accesskit")
                    .nodes
                    .into_iter()
                    .find(|(_, node)| {
                        node.label().is_some_and(|l| l.starts_with("Resumir"))
                            && node.role() == egui::accesskit::Role::Button
                    })
                    .and_then(|(_, node)| node.bounds())
                    .ok_or_else(|| "Resumir button not found".to_string())?;
                click_at(
                    &ctx,
                    egui::pos2(
                        ((bounds.x0 + bounds.x1) * 0.5) as f32,
                        ((bounds.y0 + bounds.y1) * 0.5) as f32,
                    ),
                    0.5,
                    |ui| app_r.context_notice(ui, sid_r),
                );
                let resumir_ok = !app_r.queue_held.contains(&sid_r)
                    && app_r.queued.get(&sid_r).map(Vec::as_slice)
                        == Some(["/compact".to_string()].as_slice());
                if let Some((hc, _)) = app_r.closing.remove(&sid_r) {
                    hc.stop();
                }
                if !resumir_ok {
                    return Err("Resumir did not clear stale queue_held".into());
                }

                // 3. steer com @arquivo enquanto queue_held está ativo solta queue_held.
                let dir = crate::util::TestDir::new("prop-r8-z6-2-steer");
                std::fs::write(dir.path().join("nota.txt"), "conteudo").unwrap();
                let mut st = Store::default();
                let pid_s = st.add_project(
                    "p",
                    dir.path().to_path_buf(),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                let sid_s = st.add_session(pid_s);
                let mut app_s = App::new(st, None, None);
                let (hs, _txs, _steers) = crate::slim::scripted_run_with_steers();
                app_s.runs.insert(sid_s, hs);
                app_s.queue_held.insert(sid_s);
                let ok_steer = app_s.steer(sid_s, "leia @nota.txt".into());
                let unheld = !app_s.queue_held.contains(&sid_s);
                if let Some(h) = app_s.runs.remove(&sid_s) {
                    h.stop();
                }
                if !ok_steer || !unheld {
                    return Err(format!(
                        "steer failed to unhold queue_held: ok={ok_steer} unheld={unheld}"
                    ));
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r8_z6_3_project_menu_open_workspace_switches_to_target_project_when_empty_or_pinned() {
    crate::prop_harness::check_no_shrink(
        "prop_r8_z6_3_open_ws",
        8,
        |r| {
            let n_archived = r.range(0, 2);
            let n_pinned = r.range(0, 3);
            let pinned_times = r.vec_of(n_pinned, n_pinned, |rng| 100 + rng.usize(900) as u64);
            let initial_ws_open = r.bool();
            (n_archived, n_pinned, pinned_times, initial_ws_open)
        },
        |(n_archived, _n_pinned, pinned_times, initial_ws_open)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r8-z6-3");
            let dir_a = dir.path().join("a");
            let dir_b = dir.path().join("b");
            std::fs::create_dir_all(&dir_a).unwrap();
            std::fs::create_dir_all(&dir_b).unwrap();

            let mut st = Store::default();
            st.settings.reduce_motion = true;
            st.settings.show_workspace = *initial_ws_open;
            let pid_a = st.add_project("A", dir_a, AgentKind::Slim, Autonomy::Edit);
            let pid_b = st.add_project("B", dir_b, AgentKind::Slim, Autonomy::Edit);
            let sid_a = st.add_session(pid_a);

            for _ in 0..*n_archived {
                let s_arch = st.add_session(pid_b);
                st.session_mut(s_arch).unwrap().archived = true;
            }
            let mut best_pinned: Option<(u64, u64)> = None;
            for (i, &ord) in pinned_times.iter().enumerate() {
                let s_pin = st.add_session(pid_b);
                let s = st.session_mut(s_pin).unwrap();
                s.pinned = true;
                s.created_ms = ord;
                s.updated_ms = ord;
                let key = (ord, i as u64);
                if best_pinned.is_none_or(|(bo, bi)| (ord, i as u64) >= (bo, bi)) {
                    best_pinned = Some((key.0, s_pin));
                }
            }
            st.selected_session = Some(sid_a);

            let mut app = App::new(st, None, None);
            app.ws.tab = Some(WsTab::Context);
            let mut t = 0.0;
            let proj_b = app.store.project(pid_b).unwrap().clone();

            t += 0.05;
            let out = run_frame(&ctx, t, |ui| app.project_menu(ui, &proj_b));
            let bounds = out
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .into_iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|l| l.contains("Abrir painel do projeto"))
                        && matches!(
                            node.role(),
                            egui::accesskit::Role::Button | egui::accesskit::Role::RadioButton
                        )
                })
                .and_then(|(_, node)| node.bounds())
                .ok_or_else(|| "Abrir painel do projeto missing".to_string())?;
            let pos = egui::pos2(
                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                ((bounds.y0 + bounds.y1) * 0.5) as f32,
            );
            t += 0.05;
            click_at(&ctx, pos, t, |ui| app.project_menu(ui, &proj_b));

            app.drawn.workspace = false;
            t += 0.05;
            run_frame(&ctx, t, |ui| app.frame(ui));

            if !app.store.settings.show_workspace
                || app.selected_project_id() != Some(pid_b)
                || app.ws.project != Some(pid_b)
                || !app.drawn.workspace
            {
                return Err(format!(
                    "failed to switch workspace to B: show={} sel_proj={:?} ws_proj={:?} drawn={}",
                    app.store.settings.show_workspace,
                    app.selected_project_id(),
                    app.ws.project,
                    app.drawn.workspace
                ));
            }
            match best_pinned {
                Some((_, expected_sid)) => {
                    // Empates em order_ms usam max_by_key; verificamos que selecionou uma sessão fixada de B.
                    let sel = app.store.selected_session;
                    let ok_pin = sel.is_some_and(|sid| {
                        app.store.session(sid).is_some_and(|s| {
                            s.project_id == pid_b
                                && !s.archived
                                && s.pinned
                                && s.order_ms()
                                    == app.store.session(expected_sid).unwrap().order_ms()
                        })
                    });
                    if !ok_pin {
                        return Err(format!("expected pinned session of B, got {sel:?}"));
                    }
                }
                None => {
                    if app.store.selected_session.is_some() {
                        return Err(format!(
                            "expected draft (None) for empty B, got {:?}",
                            app.store.selected_session
                        ));
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r9_z6_1_edit_project_path_change_tears_down_worktree_lane_and_agent_only_preserves_it() {
    let seed = crate::util::SeedGitRepo::new("seed-r9-z6-1", &[("a.txt", "seed\n")]);
    let seq = std::cell::Cell::new(0usize);
    crate::prop_harness::check_no_shrink(
        "prop_r9_z6_1_edit_proj_lane",
        4,
        |r| {
            let idx = seq.get();
            seq.set(idx + 1);
            let lane_name = format!("lane-{}", r.ident(4));
            let (agent_mid, agent_final) = if idx < 4 {
                (
                    if (idx & 1) == 0 {
                        AgentKind::Mock
                    } else {
                        AgentKind::Slim
                    },
                    if (idx & 2) == 0 {
                        AgentKind::Mock
                    } else {
                        AgentKind::Slim
                    },
                )
            } else {
                (
                    *r.pick(&[AgentKind::Mock, AgentKind::Slim]),
                    *r.pick(&[AgentKind::Mock, AgentKind::Slim]),
                )
            };
            let proj_name = format!("Proj_{}", r.ident(4));
            (lane_name, agent_mid, agent_final, proj_name)
        },
        |(lane_name, agent_mid, agent_final, proj_name)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r9-z6-1");
            let dir_a = dir.path().join("repo-a");
            let dir_b = dir.path().join("repo-b");
            seed.clone_to(&dir_a);
            seed.clone_to(&dir_b);

            let mut st = Store::default();
            let pid = st.add_project(proj_name, dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
            let sid = st.add_session(pid);
            st.selected_session = Some(sid);
            let mut app = App::new(st, None, None);
            app.lanes.root = Some(dir.path().join("lanes"));
            app.accounts.connected
                [crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] = true;
            app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
            app.accounts.offline = false;

            app.attach_lane_worktree(sid, lane_name)
                .map_err(|e| format!("attach_lane_worktree: {e}"))?;
            let wt_root = app
                .store
                .session(sid)
                .unwrap()
                .work
                .as_ref()
                .unwrap()
                .root
                .clone();
            if !wt_root.exists() {
                return Err("worktree root did not exist after attach".into());
            }

            let mut t = 0.0;
            let mut click_save = |app: &mut App| {
                t += 0.2;
                let _ = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                t += 0.2;
                let out = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                let bounds = out
                    .platform_output
                    .accesskit_update
                    .expect("accesskit")
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button
                    })
                    .and_then(|(_, n)| n.bounds())
                    .expect("botão Salvar");
                let pos = egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                );
                t += 0.1;
                click_at(&ctx, pos, t, |ui| app.dialogs(ui.ctx()));
            };

            // 1. Mudar agente/nome mantendo dir_a preserva s.work e s.cwd.
            app.dlg.dialog = Some(Dialog::EditProject {
                id: pid,
                name: format!("{proj_name}-v2"),
                path: dir_a.display().to_string(),
                agent: *agent_mid,
                model: String::new(),
                provider: String::new(),
                autonomy: Autonomy::Edit,
                error: String::new(),
            });
            click_save(&mut app);
            {
                let s = app.store.session(sid).unwrap();
                if s.work.is_none() || s.cwd.as_ref() != Some(&wt_root) || !wt_root.exists() {
                    return Err("same-path EditProject broke worktree lane".into());
                }
            }

            // 2. Mudar dir_a -> dir_b desmonta o worktree e limpa s.work / s.cwd.
            app.dlg.dialog = Some(Dialog::EditProject {
                id: pid,
                name: format!("{proj_name}-v3"),
                path: dir_b.display().to_string(),
                agent: *agent_final,
                model: String::new(),
                provider: String::new(),
                autonomy: Autonomy::Edit,
                error: String::new(),
            });
            click_save(&mut app);
            let s = app.store.session(sid).unwrap();
            if s.work.is_some() || s.cwd.is_some() || wt_root.exists() {
                return Err("path-change EditProject left stale worktree lane".into());
            }
            let proj_b = app.store.project(pid).unwrap().clone();
            if app.active_workspace_dir(&proj_b) != dir_b {
                return Err("active_workspace_dir did not update to dir_b".into());
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r9_z6_2_markdown_copy_section_is_hidden_on_partial_slices_and_copies_full_section() {
    let find_btn = |out: &egui::FullOutput, label: &str| -> Option<egui::Pos2> {
        out.platform_output
            .accesskit_update
            .as_ref()?
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label() == Some(label)
                    && matches!(
                        n.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::Link
                    )
            })
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
    };

    crate::prop_harness::check_no_shrink(
        "prop_r9_z6_2_copy_section_partial",
        20,
        |r| {
            let para_count = r.range(22, 28);
            let sec1_title = format!("Secao_{}", r.ident(5));
            let sec2_title = format!("Fim_{}", r.ident(5));
            let h_level = *r.pick(&["#", "##"]);
            (para_count, sec1_title, sec2_title, h_level)
        },
        |(para_count, sec1_title, sec2_title, h_level)| {
            let ctx = headless();
            ctx.enable_accesskit();
            // 1. Mensagem longa recolhida: oculta "Copiar esta seção"; inteira: copia exatamente a seção 1.
            let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
            app.store.settings.reduce_motion = true;
            app.store.selected_session = Some(sid);

            let mut long_md = format!("{h_level} {sec1_title}\n\n");
            for k in 0..*para_count {
                long_md.push_str(&format!(
                    "Paragrafo {k} com conteudo suficiente para passar do limite longo da resposta no teste.\n\n"
                ));
            }
            let last_para_tag = format!("Paragrafo {}", para_count - 1);
            long_md.push_str(&format!(
                "{h_level} {sec2_title}\n\nTexto final da secao.\n"
            ));
            app.store
                .session_mut(sid)
                .unwrap()
                .messages
                .push(Msg::Assistant { text: long_md });

            let mut t = 0.05;
            let out0 = run_frame(&ctx, t, |ui| app.transcript(ui, sid));
            let fold_pos =
                find_btn(&out0, "Recolher").ok_or_else(|| "link Recolher missing".to_string())?;
            t += 0.05;
            click_at(&ctx, fold_pos, t, |ui| app.transcript(ui, sid));

            for step in 0..14 {
                t += 0.03;
                let pos = egui::pos2(120.0, 20.0 + step as f32 * 16.0);
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
                    app.transcript(ui, sid);
                });
                out.textures_delta.clear();
                if find_btn(&out, "Copiar esta seção").is_some() {
                    return Err("Copiar esta seção exposed on folded partial slice".into());
                }
            }

            t += 0.05;
            let out1 = run_frame(&ctx, t, |ui| app.transcript(ui, sid));
            let unfold_pos = find_btn(&out1, "Mostrar a resposta inteira")
                .ok_or_else(|| "Mostrar a resposta inteira missing".to_string())?;
            t += 0.05;
            click_at(&ctx, unfold_pos, t, |ui| app.transcript(ui, sid));

            let mut copy_pos = None;
            for step in 0..14 {
                t += 0.03;
                let pos = egui::pos2(120.0, 20.0 + step as f32 * 16.0);
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
                    app.transcript(ui, sid);
                });
                out.textures_delta.clear();
                if let Some(p) = find_btn(&out, "Copiar esta seção") {
                    copy_pos = Some(p);
                    break;
                }
            }
            let copy_pos = copy_pos
                .ok_or_else(|| "Copiar esta seção missing on unfolded message".to_string())?;
            t += 0.05;
            let mut copied = String::new();
            for pressed in [true, false] {
                let ev = vec![
                    egui::Event::PointerMoved(copy_pos),
                    egui::Event::PointerButton {
                        pos: copy_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ];
                let mut out = ctx.run_ui(input(t, ev), |ui| app.transcript(ui, sid));
                out.textures_delta.clear();
                for cmd in out.platform_output.commands {
                    if let egui::OutputCommand::CopyText(s) = cmd {
                        copied = s;
                    }
                }
            }
            if !copied.contains(sec1_title)
                || !copied.contains(&last_para_tag)
                || copied.contains(sec2_title)
            {
                return Err(format!("copied section mismatch: {copied:?}"));
            }

            // 2. Streaming com stable_blocks: nunca expõe "Copiar esta seção" sobre stable_blocks.
            let (mut app_s, _, sid_s) = app_with(AgentKind::Slim, Autonomy::Edit);
            app_s.store.settings.reduce_motion = true;
            app_s.store.selected_session = Some(sid_s);
            let (h, _tx) = crate::slim::scripted_run();
            app_s.runs.insert(sid_s, h);
            app_s.store.session_mut(sid_s).unwrap().messages.push(Msg::Assistant {
                text: format!("{h_level} {sec1_title}\n\nParagrafo estavel antes do fim.\n\nParagrafo ainda chegando"),
            });
            for step in 0..10 {
                t += 0.03;
                let pos = egui::pos2(120.0, 16.0 + step as f32 * 16.0);
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(pos)]), |ui| {
                    app_s.transcript(ui, sid_s);
                });
                out.textures_delta.clear();
                if find_btn(&out, "Copiar esta seção").is_some() {
                    if let Some(hr) = app_s.runs.remove(&sid_s) {
                        hr.stop();
                    }
                    return Err("Copiar esta seção exposed on streaming stable_blocks".into());
                }
            }
            let stable_ok = app_s
                .tcache
                .stream_md
                .as_ref()
                .is_some_and(|s| s.stable_blocks.len() > 1);
            if let Some(hr) = app_s.runs.remove(&sid_s) {
                hr.stop();
            }
            if !stable_ok {
                return Err("precondition: stable_blocks.len() <= 1".into());
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r9_z6_3_sidebar_rail_selects_most_recent_pinned_session_on_pinned_only_project() {
    crate::prop_harness::check_no_shrink(
        "prop_r9_z6_3_rail_pinned",
        32,
        |r| {
            let n_archived = r.range(0, 2);
            let n_pinned = r.range(1, 3);
            let pinned_orders = r.vec_of(n_pinned, n_pinned, |rng| 100 + rng.usize(900) as u64);
            (n_archived, n_pinned, pinned_orders)
        },
        |(n_archived, _n_pinned, pinned_orders)| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r9-z6-3");
            let dir_a = dir.path().join("a");
            let dir_b = dir.path().join("b");
            std::fs::create_dir_all(&dir_a).unwrap();
            std::fs::create_dir_all(&dir_b).unwrap();

            let mut st = Store::default();
            st.settings.reduce_motion = true;
            st.settings.sidebar_collapsed = true;
            let pid_a = st.add_project("A", dir_a, AgentKind::Slim, Autonomy::Edit);
            let pid_b = st.add_project("B", dir_b, AgentKind::Slim, Autonomy::Edit);
            let sid_a = st.add_session(pid_a);

            for _ in 0..*n_archived {
                let s_arch = st.add_session(pid_b);
                st.session_mut(s_arch).unwrap().archived = true;
            }
            let mut max_order = 0u64;
            for &ord in pinned_orders {
                let s_pin = st.add_session(pid_b);
                let s = st.session_mut(s_pin).unwrap();
                s.pinned = true;
                s.created_ms = ord;
                s.updated_ms = ord;
                max_order = max_order.max(ord);
            }
            st.selected_session = Some(sid_a);

            let mut app = App::new(st, None, None);
            let out = run_frame(&ctx, 0.05, |ui| app.sidebar_rail(ui));
            let bounds = out
                .platform_output
                .accesskit_update
                .expect("accesskit")
                .nodes
                .into_iter()
                .find(|(_, node)| {
                    node.label() == Some("Projeto: B")
                        && node.role() == egui::accesskit::Role::Button
                })
                .and_then(|(_, node)| node.bounds())
                .ok_or_else(|| "Projeto: B dot not found".to_string())?;
            let pos = egui::pos2(
                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                ((bounds.y0 + bounds.y1) * 0.5) as f32,
            );
            click_at(&ctx, pos, 0.1, |ui| app.sidebar_rail(ui));

            let selected_ok = app.store.selected_session.is_some_and(|sid| {
                app.store.session(sid).is_some_and(|s| {
                    s.project_id == pid_b && !s.archived && s.pinned && s.order_ms() == max_order
                })
            });
            if !selected_ok {
                return Err(format!(
                    "rail did not select most recent pinned session (max_order={max_order}), got {:?}",
                    app.store.selected_session
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn prop_r10_z6_1_edit_project_stops_swarm_clears_rings_and_tears_down_swarm_worktrees_on_path_change()
 {
    use crate::swarm::board::{Board, Entry};
    use crate::swarm::engine::{Engine, Host};
    use crate::swarm::mentions::COORDINATOR;
    use crate::swarm::roster::{APP, Control, MemberSpec, Role, Workspace};

    let seed = crate::util::SeedGitRepo::new("seed-r10-z6-1", &[("a.txt", "seed\n")]);
    crate::prop_harness::check_no_shrink(
        "prop_r10_z6_1_edit_proj_swarm",
        4,
        |r| {
            let worker_name = format!("worker_{}", r.ident(4));
            let guest_name = format!("guest_{}", r.ident(4));
            let ring_on_coord = r.bool();
            let ring_on_worker = r.bool();
            let halt_worker = r.bool();
            let agent_mid = *r.pick(&[AgentKind::Mock, AgentKind::Slim]);
            let agent_final = *r.pick(&[AgentKind::Mock, AgentKind::Slim]);
            (
                worker_name,
                guest_name,
                ring_on_coord,
                ring_on_worker,
                halt_worker,
                agent_mid,
                agent_final,
            )
        },
        |(
            worker_name,
            guest_name,
            ring_on_coord,
            ring_on_worker,
            halt_worker,
            agent_mid,
            agent_final,
        )| {
            let ctx = headless();
            ctx.enable_accesskit();
            let dir = crate::util::TestDir::new("prop-r10-z6-1");
            let dir_a = dir.path().join("repo-a");
            let dir_b = dir.path().join("repo-b");
            seed.clone_to(&dir_a);
            seed.clone_to(&dir_b);

            let mut st = Store::default();
            let pid = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
            let coord_sid = st.add_session(pid);
            st.selected_session = Some(coord_sid);
            let mut app = App::new(st, None, None);
            app.swarm.root = dir.path().join("swarms");
            app.accounts.connected
                [crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] = true;
            app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
            app.accounts.offline = false;

            let eng = Engine::create(&app.swarm.root, pid, coord_sid, AgentKind::Slim, "").unwrap();
            let swarm_id = eng.id().to_string();
            app.store.session_mut(coord_sid).unwrap().swarm = Some(store::SwarmLink::new(
                swarm_id.clone(),
                COORDINATOR,
                Role::Coordinator,
            ));
            app.swarm.engines.insert(swarm_id.clone(), eng);

            let worker_spec = MemberSpec {
                name: worker_name.clone(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Slim,
                workspace: Workspace::Copy,
                readonly: false,
                with: String::new(),
                channels: Vec::new(),
            };
            let worker_sid = Host::create_session(&mut app, &swarm_id, &worker_spec, None)
                .map_err(|e| format!("create worker: {e}"))?;
            let guest_spec = MemberSpec {
                name: guest_name.clone(),
                role: Role::Worker,
                role_line: String::new(),
                model: String::new(),
                created_by: COORDINATOR.into(),
                session_id: 0,
                agent: AgentKind::Slim,
                workspace: Workspace::Same,
                readonly: true,
                with: worker_name.clone(),
                channels: Vec::new(),
            };
            let guest_sid = Host::create_session(&mut app, &swarm_id, &guest_spec, None)
                .map_err(|e| format!("create guest: {e}"))?;

            {
                let mut eng = app.swarm.engines.remove(&swarm_id).unwrap();
                let board = Board::at(&eng.dir);
                for (spec, sid) in [(worker_spec, worker_sid), (guest_spec, guest_sid)] {
                    board
                        .append(Entry::control(
                            APP,
                            Control::Add {
                                member: MemberSpec {
                                    session_id: sid,
                                    ..spec
                                },
                            },
                        ))
                        .unwrap();
                }
                eng.poll(&mut app).unwrap();
                app.swarm.engines.insert(swarm_id.clone(), eng);
            }

            let worker_wt = app.store.session(worker_sid).unwrap().work.clone().unwrap();
            if !worker_wt.root.exists() {
                return Err("worker_wt missing".into());
            }

            let mut t = 0.0;
            let mut click_save = |app: &mut App| {
                t += 0.2;
                let _ = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                t += 0.2;
                let out = run_frame(&ctx, t, |ui| app.dialogs(ui.ctx()));
                let bounds = out
                    .platform_output
                    .accesskit_update
                    .expect("accesskit")
                    .nodes
                    .iter()
                    .find(|(_, n)| {
                        n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button
                    })
                    .and_then(|(_, n)| n.bounds())
                    .expect("botão Salvar");
                let pos = egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                );
                t += 0.1;
                click_at(&ctx, pos, t, |ui| app.dialogs(ui.ctx()));
            };

            // 1. Trocar agente (mantendo dir_a) para o motor, limpa rings/halted e preserva worktrees.
            if *agent_mid != AgentKind::Slim {
                let (h, _tx) = crate::slim::scripted_run();
                app.runs.insert(worker_sid, h);
                if *ring_on_worker {
                    app.swarm.rings.insert(worker_sid, "wake w".into());
                }
                if *ring_on_coord {
                    app.swarm.rings.insert(coord_sid, "wake c".into());
                }
                if *halt_worker {
                    app.swarm.halted.insert(worker_sid);
                }
                app.dlg.dialog = Some(Dialog::EditProject {
                    id: pid,
                    name: "A".into(),
                    path: dir_a.display().to_string(),
                    agent: *agent_mid,
                    model: String::new(),
                    provider: String::new(),
                    autonomy: Autonomy::Edit,
                    error: String::new(),
                });
                click_save(&mut app);

                if !app.swarm.engines.get(&swarm_id).unwrap().meta.stopped
                    || app.swarm.rings.contains_key(&worker_sid)
                    || app.swarm.rings.contains_key(&coord_sid)
                    || app.swarm.halted.contains(&worker_sid)
                    || !app.runs.is_empty()
                {
                    return Err("agent change failed to stop swarm or clear rings/halted".into());
                }
                app.send_queued();
                app.swarm_pump(&[], true);
                if !app.runs.is_empty() {
                    return Err("stopped swarm woke up after agent change".into());
                }
                let w = app.store.session(worker_sid).unwrap();
                if w.work.is_none()
                    || w.cwd.as_ref() != Some(&worker_wt.cwd)
                    || !worker_wt.root.exists()
                {
                    return Err("agent-only change dropped swarm worktree".into());
                }
                if app.store.session(guest_sid).unwrap().cwd.as_ref() != Some(&worker_wt.cwd) {
                    return Err("agent-only change dropped guest cwd".into());
                }
            }

            // 2. Mudar dir_a -> dir_b para o swarm e desmonta worktrees de worker e guest.
            app.swarm.engines.get_mut(&swarm_id).unwrap().meta.stopped = false;
            let (h2, _tx2) = crate::slim::scripted_run();
            app.runs.insert(coord_sid, h2);
            app.swarm.rings.insert(worker_sid, "wake b".into());
            app.swarm.halted.insert(coord_sid);
            app.dlg.dialog = Some(Dialog::EditProject {
                id: pid,
                name: "A".into(),
                path: dir_b.display().to_string(),
                agent: *agent_final,
                model: String::new(),
                provider: String::new(),
                autonomy: Autonomy::Edit,
                error: String::new(),
            });
            click_save(&mut app);

            if !app.swarm.engines.get(&swarm_id).unwrap().meta.stopped
                || app.swarm.rings.contains_key(&worker_sid)
                || app.swarm.halted.contains(&coord_sid)
                || !app.runs.is_empty()
            {
                return Err("path change failed to stop swarm or clear rings/halted".into());
            }
            app.send_queued();
            app.swarm_pump(&[], true);
            if !app.runs.is_empty() {
                return Err("stopped swarm woke up after path change".into());
            }
            let worker = app.store.session(worker_sid).unwrap();
            let guest = app.store.session(guest_sid).unwrap();
            if worker.work.is_some()
                || worker.cwd.is_some()
                || guest.work.is_some()
                || guest.cwd.is_some()
                || worker_wt.root.exists()
            {
                return Err("path change left swarm worktree or guest cwd attached".into());
            }
            Host::work_drop(&mut app, worker_sid).map_err(|e| format!("work_drop: {e}"))?;
            Ok(())
        },
    );
}

#[test]
fn sidebar_search_hits_cache_and_prefix_narrowing_match_full_scan() {
    let mut st = Store::default();
    let pid = st.add_project(
        "proj",
        PathBuf::from("/tmp/proj"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let s1 = st.add_session(pid);
    let s2 = st.add_session(pid);
    let s3 = st.add_session(pid);

    st.session_mut(s1).unwrap().title = "Refatorar parser".into();
    st.session_mut(s2).unwrap().title = "Outro título".into();
    st.session_mut(s2).unwrap().messages.push(Msg::Assistant {
        text: "Consertando parágrafo e parser_v2".into(),
    });
    st.session_mut(s3).unwrap().title = "Terceira".into();
    st.session_mut(s3).unwrap().messages.push(Msg::User {
        text: "Sem relação alguma".into(),
        at_ms: 1,
        model: String::new(),
    });

    let mut app = App::new(st, None, None);

    // 1. Consulta inicial "par": s1 (título) e s2 (mensagem), s3 fica fora.
    let h1 = app.search_hits("par");
    assert_eq!(h1, HashSet::from([s1, s2]));
    app.sidebar.query = "par".into();
    assert_eq!(app.search_snippet(s1), None);
    assert_eq!(
        app.search_snippet(s2),
        Some("Consertando parágrafo e parser_v2")
    );

    // 2. Repetição idêntica: atinge o cache O(1) e devolve exatamente os mesmos ids.
    assert_eq!(app.search_hits("par"), h1);

    // 3. Estreitamento incremental por prefixo: "pars" mantém s1 e s2 (agora bate em parser_v2).
    let h2 = app.search_hits("pars");
    assert_eq!(h2, HashSet::from([s1, s2]));

    // 4. Prefixo mais específico: "parser_v2" remove s1 e deixa só s2.
    let h3 = app.search_hits("parser_v2");
    assert_eq!(h3, HashSet::from([s2]));

    // 5. Consulta não-prefixo (backspace / nova palavra): reavalia todas as sessões.
    let h4 = app.search_hits("relação");
    assert_eq!(h4, HashSet::from([s3]));

    // 6. Mutação de sessão invalida sessions_sig e SearchStamp.
    app.store
        .session_mut(s1)
        .unwrap()
        .messages
        .push(Msg::Assistant {
            text: "Nova relação adicionada".into(),
        });
    let h5 = app.search_hits("relação");
    assert_eq!(h5, HashSet::from([s1, s3]));
}

fn assert_tool_facts_eq(name: &str, input: &str) -> Result<(), String> {
    let fast = ToolFacts::read(name, input);
    let slow = ToolFacts::read_slow(name, input);
    if fast.key != slow.key {
        return Err(format!(
            "key mismatch for {name}: {:?} vs {:?}",
            fast.key, slow.key
        ));
    }
    if fast.summary != slow.summary {
        return Err(format!(
            "summary mismatch for {name} on {input:?}:\nfast: {:?}\nslow: {:?}",
            fast.summary, slow.summary
        ));
    }
    if fast.files != slow.files {
        return Err(format!(
            "files mismatch for {name} on {input:?}: {:?} vs {:?}",
            fast.files, slow.files
        ));
    }
    if fast.stats != slow.stats {
        return Err(format!(
            "stats mismatch for {name} on {input:?}: {:?} vs {:?}",
            fast.stats, slow.stats
        ));
    }
    if fast.todos != slow.todos {
        return Err(format!(
            "todos mismatch for {name} on {input:?}: {:?} vs {:?}",
            fast.todos, slow.todos
        ));
    }
    let standalone_sum = tool_summary(input);
    if standalone_sum != slow.summary {
        return Err(format!(
            "tool_summary mismatch on {input:?}: {standalone_sum:?} vs {:?}",
            slow.summary
        ));
    }
    let standalone_files = edited_files(name, input);
    if standalone_files != slow.files {
        return Err(format!(
            "edited_files mismatch for {name}: {standalone_files:?} vs {:?}",
            slow.files
        ));
    }
    let standalone_stats = edit_stats(name, input);
    if standalone_stats != slow.stats {
        return Err(format!(
            "edit_stats mismatch for {name}: {standalone_stats:?} vs {:?}",
            slow.stats
        ));
    }
    let standalone_todos = todo_items(name, input);
    if standalone_todos != slow.todos {
        return Err(format!(
            "todo_items mismatch for {name}: {standalone_todos:?} vs {:?}",
            slow.todos
        ));
    }
    Ok(())
}

#[test]
fn tool_facts_fast_matches_slow_on_all_shapes() {
    let long_lf = "    let line_value = compute(x, y);\n".repeat(12);
    let long_crlf = "    let line_value = compute(x, y);\r\n".repeat(12);
    let boundary_63 = format!("{}\\nrest", "a".repeat(63));
    let boundary_127 = format!("{}\\nrest", "b".repeat(127));
    let raw_63 = "x".repeat(63) + "\n" + &"y".repeat(64) + "\n" + &"z".repeat(70);

    let cases: Vec<(&str, String)> = vec![
        ("Edit", "{}".into()),
        (
            "Edit",
            r#"{"file_path":"src/a.rs","old_string":"","new_string":""}"#.into(),
        ),
        (
            "Edit",
            r#"{"new_string":"a\r\nb\r\n","old_string":"a\rb\r","file_path":"src/crlf.rs"}"#.into(),
        ),
        (
            "Edit",
            r#"{"new_string":"\n","old_string":"\n\r","path":"src/nl.rs"}"#.into(),
        ),
        (
            "Edit",
            r#"{"old_string":"a\\nb\n","new_string":"\"hi\"\n\n","notebook_path":"nb.ipynb"}"#.into(),
        ),
        (
            "Edit",
            serde_json::json!({
                "old_string": long_lf,
                "new_string": long_crlf,
                "file_path": "src/long.rs"
            })
            .to_string(),
        ),
        (
            "Edit",
            serde_json::json!({
                "file_path": "src/b63.rs",
                "old_string": raw_63,
                "new_string": format!("{raw_63}\n"),
            })
            .to_string(),
        ),
        (
            "Edit",
            format!(
                r#"{{"old_string":"{boundary_63}","new_string":"{boundary_127}","file_path":"src/esc.rs"}}"#
            ),
        ),
        (
            "Edit",
            r#"{"old_string":"a\u000ab","new_string":"x\u0041y","file_path":"u.rs"}"#.into(),
        ),
        (
            "Edit",
            r#"{"added":12,"removed":7,"file_path":"src/counts.rs"}"#.into(),
        ),
        (
            "Edit",
            r#"{"added":1.0,"removed":7,"old_string":"a\nb","new_string":"c"}"#.into(),
        ),
        (
            "Edit",
            r#"{"file_path":123,"path":"fallback.rs","old_string":"a","old_string":null,"content":"1\n2\n"}"#.into(),
        ),
        (
            "Edit",
            r#"{"file_path":"first.rs","file_path":null,"patch":"","input":"*** Update File: ign.rs\n+a"}"#.into(),
        ),
        (
            "MultiEdit",
            r#"{"edits":[],"file_path":"src/empty_multi.rs"}"#.into(),
        ),
        (
            "MultiEdit",
            r#"{"edits":[123,null,{"new_string":"a\nb"},{"old_string":"x\ny\n"},{"new_string":9,"old_string":"z"}],"file_path":"m.rs"}"#.into(),
        ),
        (
            "MultiEdit",
            serde_json::json!({
                "file_path": "src/multi_big.rs",
                "edits": [
                    {"old_string": "a\nb", "new_string": "1\n2\n3"},
                    {"old_string": long_lf, "new_string": long_crlf},
                ]
            })
            .to_string(),
        ),
        (
            "Write",
            r#"{"content":"","file_path":"empty.txt"}"#.into(),
        ),
        (
            "Write",
            serde_json::json!({"file_path":"café/ação.rs","content": format!("olá\n{long_lf}🦀")}).to_string(),
        ),
        (
            "apply_patch",
            serde_json::json!({"input": "*** Begin Patch\n*** Update File: src/m.rs\n@@\n-old\n+new\n+more\n*** End Patch"}).to_string(),
        ),
        ("Edição", "update src/a.rs\nadd src/b.rs".into()),
        ("EDIÇÃO", r#"{"file_path":"src/pt.rs","content":"a\nb"}"#.into()),
        (
            "TodoWrite",
            serde_json::json!({
                "todos": [
                    {"content": "Step 1", "status": "completed"},
                    {"content": "Step 2", "status": "in_progress"},
                    {"content": "Step 3", "status": "cancelled"},
                    {"step": "Step 4", "status": "active"},
                    {"text": "Step 5", "status": "done"},
                    {"description": "Step 6", "status": "pending"},
                ]
            })
            .to_string(),
        ),
        (
            "TodoWrite",
            r#"{"todos":null,"plan":[{"content":"Should ignore","status":"pending"}]}"#.into(),
        ),
        (
            "update_plan",
            r#"{"plan":[{"status":"completed","step":"Unsorted keys"},{"step":"Two\nLines","status":"canceled"}]}"#.into(),
        ),
        (
            "write_todos",
            " { \n \"todos\" : [ { \"description\" : \"A\\/B\" , \"status\" : \"in_progress\" } ] } ".into(),
        ),
        (
            "TodoWrite",
            serde_json::json!({
                "todos": (0..8).map(|i| serde_json::json!({"content": format!("Long todo item number {i} with extra text"), "status": "pending"})).collect::<Vec<_>>()
            }).to_string(),
        ),
        (
            "Bash",
            r#"{"prompt":"p","description":"d","query":"q","url":"u","pattern":"pat","path":"pa","file_path":"fp","command":"echo 1\necho 2","role":"r"}"#.into(),
        ),
        (
            "Bash",
            r#"{"prompt":"p","description":"d","command":123,"path":"pa\r\nnext","pattern":"pat"}"#.into(),
        ),
        (
            "Read",
            r#"{"file_path":"\nleading_nl"}"#.into(),
        ),
        ("Grep", r#"{"pattern":"fn\\s+foo\r"}"#.into()),
        ("Other", r#""plain json string\nsecond""#.into()),
        ("Other", "[1, 2, true, null]".into()),
        ("Other", "null".into()),
        ("Other", "not json\nsecond line".into()),
        ("Edit", r#"{"file_path":"src/a.rs"} trailing"#.into()),
        ("Edit", r#"{"file_path":"src/a.rs",}"#.into()),
    ];

    for (name, input) in cases {
        assert_tool_facts_eq(name, &input).unwrap();
    }
}

#[test]
fn prop_tool_facts_fast_equals_slow() {
    fn push_rand_text(r: &mut crate::prop_harness::PropRng, out: &mut String) {
        let len = r.usize(260);
        for _ in 0..len {
            match r.usize(16) {
                0 => out.push('\n'),
                1 => out.push_str("\r\n"),
                2 => out.push('\r'),
                3 => out.push('\\'),
                4 => out.push('"'),
                5 => out.push('/'),
                6 => out.push('\t'),
                7 => out.push('é'),
                8 => out.push('n'),
                _ => out.push((b'a' + r.usize(26) as u8) as char),
            }
        }
    }

    fn json_escape_manual(s: &str, with_u: bool) -> String {
        let mut out = String::from("\"");
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str(if with_u { "\\u000a" } else { "\\n" }),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '/' => out.push_str(if with_u { "\\/" } else { "/" }),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    let tools = [
        "Edit",
        "MultiEdit",
        "Write",
        "TodoWrite",
        "update_plan",
        "write_todos",
        "Bash",
        "Read",
        "Grep",
        "Edição",
    ];
    let keys = [
        "role",
        "command",
        "file_path",
        "path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
        "old_string",
        "new_string",
        "content",
        "patch",
        "input",
        "extra",
    ];

    crate::prop_harness::check(
        "prop_tool_facts_fast_equals_slow",
        512,
        |r| {
            let name = tools[r.usize(tools.len())].to_string();
            let mode = r.usize(10);
            if mode == 0 {
                // Entrada não-JSON ou JSON inválido.
                let mut raw = String::new();
                if r.bool() {
                    raw.push_str("{\"file_path\":\"a.rs\",");
                } else {
                    raw.push_str("update src/a.rs\n+added\n-removed");
                }
                if r.bool() {
                    raw.push_str(" trailing");
                }
                return (name, raw);
            }

            let pretty = r.bool();
            let sep = if pretty { ": " } else { ":" };
            let comma = if pretty { ",\n  " } else { "," };
            let mut obj = String::from(if pretty { "{\n  " } else { "{" });
            let n_fields = 1 + r.usize(7);
            for idx in 0..n_fields {
                if idx > 0 {
                    obj.push_str(comma);
                }
                let k = match r.usize(5) {
                    0 if name == "TodoWrite" || name == "update_plan" || name == "write_todos" => {
                        if r.bool() {
                            "todos"
                        } else {
                            "plan"
                        }
                    }
                    1 if name == "MultiEdit" => "edits",
                    2 => {
                        if r.bool() {
                            "added"
                        } else {
                            "removed"
                        }
                    }
                    _ => keys[r.usize(keys.len())],
                };
                obj.push('"');
                obj.push_str(k);
                obj.push('"');
                obj.push_str(sep);

                if k == "edits" {
                    obj.push('[');
                    let m = r.usize(4);
                    for j in 0..m {
                        if j > 0 {
                            obj.push(',');
                        }
                        if r.usize(6) == 0 {
                            obj.push_str("null");
                        } else {
                            let mut o = String::new();
                            let mut nw = String::new();
                            push_rand_text(r, &mut o);
                            push_rand_text(r, &mut nw);
                            let u = r.usize(8) == 0;
                            if r.bool() {
                                obj.push_str(&format!(
                                    "{{\"old_string\":{},\"new_string\":{}}}",
                                    json_escape_manual(&o, u),
                                    json_escape_manual(&nw, u)
                                ));
                            } else {
                                obj.push_str(&format!(
                                    "{{\"new_string\":{},\"old_string\":{}}}",
                                    json_escape_manual(&nw, u),
                                    json_escape_manual(&o, u)
                                ));
                            }
                        }
                    }
                    obj.push(']');
                } else if k == "todos" || k == "plan" {
                    if r.usize(8) == 0 {
                        obj.push_str("null");
                    } else {
                        obj.push('[');
                        let m = r.usize(5);
                        let tkeys = ["content", "step", "text", "description"];
                        let statuses = [
                            "completed",
                            "done",
                            "in_progress",
                            "active",
                            "pending",
                            "cancelled",
                            "canceled",
                            "unknown",
                        ];
                        for j in 0..m {
                            if j > 0 {
                                obj.push(',');
                            }
                            let mut txt = String::new();
                            push_rand_text(r, &mut txt);
                            let tk = tkeys[r.usize(tkeys.len())];
                            let st = statuses[r.usize(statuses.len())];
                            let u = r.usize(10) == 0;
                            if r.bool() {
                                obj.push_str(&format!(
                                    "{{\"{tk}\":{},\"status\":\"{st}\"}}",
                                    json_escape_manual(&txt, u)
                                ));
                            } else {
                                obj.push_str(&format!(
                                    "{{\"status\":\"{st}\",\"{tk}\":{}}}",
                                    json_escape_manual(&txt, u)
                                ));
                            }
                        }
                        obj.push(']');
                    }
                } else if k == "added" || k == "removed" {
                    match r.usize(4) {
                        0 => obj.push_str(&r.usize(500).to_string()),
                        1 => obj.push_str("-1"),
                        2 => obj.push_str("1.5"),
                        _ => obj.push_str("\"4\""),
                    }
                } else if r.usize(7) == 0 {
                    obj.push_str(["null", "123", "true", "[]", "{}"][r.usize(5)]);
                } else {
                    let mut txt = String::new();
                    push_rand_text(r, &mut txt);
                    obj.push_str(&json_escape_manual(&txt, r.usize(12) == 0));
                }
            }
            obj.push_str(if pretty { "\n}" } else { "}" });
            (name, obj)
        },
        |_| Vec::new(),
        |(name, input)| assert_tool_facts_eq(name, input),
    );
}

#[test]
fn select_session_skips_rev_bump_when_already_read() {
    let (mut app, pid, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    let rev0 = app.store.session(sid).unwrap().rev;
    assert!(!app.store.session(sid).unwrap().unread);
    app.select_session(sid);
    assert_eq!(app.store.session(sid).unwrap().rev, rev0);

    let other = app.store.add_session(pid);
    app.store.session_mut(other).unwrap().unread = true;
    let rev_other = app.store.session(other).unwrap().rev;
    app.select_session(other);
    let s = app.store.session(other).unwrap();
    assert!(!s.unread);
    assert_eq!(s.rev, rev_other + 1);
}

#[test]
fn purge_session_runtime_cleans_all_session_caches_and_ui() {
    let (mut app, pid, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    let other = app.store.add_session(pid);
    let dummy_entry = HeightEntry {
        len: 4,
        sig: 1,
        flags: 0,
        sizes: TwoWidths([(300.0, 40.0), (0.0, 0.0)]),
    };
    app.tcache.msg_heights.insert((sid, 0), dummy_entry);
    app.tcache.msg_heights.insert((other, 0), dummy_entry);
    app.tcache.user_heights.insert((sid, 0), dummy_entry);
    app.tcache.user_heights.insert((other, 0), dummy_entry);
    app.tcache.stream_md = Some(StreamMdState {
        sid,
        msg_idx: 0,
        counted_bytes: 0,
        counted_chars: 0,
        stable_bytes: 0,
        stable_blocks: Vec::new(),
        last_shown_chars: 0,
        last_shown_bytes: 0,
    });
    app.tcache.find_hits = Some((sid, 1, 1, "x".into(), std::rc::Rc::from([0usize])));
    let stamp = SearchStamp {
        messages: 0,
        updated_ms: 0,
        title_hash: 0,
    };
    app.sidebar.memo.1.insert(sid, (stamp, Some(None), 0));
    app.sidebar.blooms.insert(sid, (stamp, [0u64; 16]));
    app.archiving.insert(sid, 0.0);
    app.unarchived_at.insert(sid, 0.0);
    app.subagent_ui.panel_opened.insert(sid);
    app.subagent_ui
        .live_md
        .insert((sid, "sub1".into()), subagents::SubagentStreamMd::default());
    app.subagent_ui.focus = Some((sid, "sub1".into()));
    app.new_from = Some((sid, Some(1)));
    app.comp.head_attached = Some((sid, "msg".into(), true));
    app.ui_state_mut(sid).tray_open = Some(TrayPart::Queue);
    app.ui_state_mut(other).tray_open = Some(TrayPart::Plan);

    app.purge_session_runtime(sid);

    assert!(!app.tcache.msg_heights.contains_key(&(sid, 0)));
    assert!(app.tcache.msg_heights.contains_key(&(other, 0)));
    assert!(!app.tcache.user_heights.contains_key(&(sid, 0)));
    assert!(app.tcache.user_heights.contains_key(&(other, 0)));
    assert!(app.tcache.stream_md.is_none());
    assert!(app.tcache.find_hits.is_none());
    assert!(!app.sidebar.memo.1.contains_key(&sid));
    assert!(!app.sidebar.blooms.contains_key(&sid));
    assert!(!app.archiving.contains_key(&sid));
    assert!(!app.unarchived_at.contains_key(&sid));
    assert!(!app.subagent_ui.panel_opened.contains(&sid));
    assert!(!app.subagent_ui.live_md.contains_key(&(sid, "sub1".into())));
    assert!(app.subagent_ui.focus.is_none());
    assert!(app.new_from.is_none());
    assert!(app.comp.head_attached.is_none());
    assert!(!app.session_ui.contains_key(&sid));
    assert!(app.session_ui.contains_key(&other));
}

#[test]
fn invalidate_msg_caches_from_prunes_heights_at_and_after_cut() {
    let (mut app, pid, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    let other = app.store.add_session(pid);
    let dummy = HeightEntry {
        len: 4,
        sig: 1,
        flags: 0,
        sizes: TwoWidths([(300.0, 40.0), (0.0, 0.0)]),
    };
    for idx in [0usize, 2, 3] {
        app.tcache.msg_heights.insert((sid, idx), dummy);
        app.tcache.user_heights.insert((sid, idx), dummy);
    }
    app.tcache.msg_heights.insert((other, 3), dummy);

    app.invalidate_msg_caches_from(sid, 2);

    assert!(app.tcache.msg_heights.contains_key(&(sid, 0)));
    assert!(!app.tcache.msg_heights.contains_key(&(sid, 2)));
    assert!(!app.tcache.msg_heights.contains_key(&(sid, 3)));
    assert!(!app.tcache.user_heights.contains_key(&(sid, 0)));
    assert!(!app.tcache.user_heights.contains_key(&(sid, 2)));
    assert!(app.tcache.msg_heights.contains_key(&(other, 3)));
}

#[test]
fn snap_streaming_boundary_avoids_splitting_words_and_utf8() {
    use super::transcript::snap_streaming_boundary;
    let s = "Olá mundo Rust";
    let cut = snap_streaming_boundary(s, "Olá mun".len());
    assert_eq!(&s[..cut], "Olá ");
    assert_eq!(snap_streaming_boundary(s, s.len()), s.len());
    assert_eq!(snap_streaming_boundary(s, 0), 0);

    let utf8 = "ação rápida";
    let mid_utf8 = "ação ".len() + 2;
    let snapped = snap_streaming_boundary(utf8, mid_utf8);
    assert!(utf8.is_char_boundary(snapped));
    assert_eq!(&utf8[..snapped], "ação ");

    let long_token = "a".repeat(48);
    assert_eq!(snap_streaming_boundary(&long_token, 40), 40);
}

#[test]
fn sanitize_streaming_tail_handles_unclosed_inline_delimiters() {
    assert_eq!(sanitize_streaming_tail("Use `foo"), "Use ");
    assert_eq!(sanitize_streaming_tail("Texto **imp"), "Texto ");
    assert_eq!(sanitize_streaming_tail("Algo ~~ris"), "Algo ");
    assert_eq!(sanitize_streaming_tail("Veja [label"), "Veja ");
    let balanced = "Use `foo` **ok** ~~x~~ [d](https://a)";
    assert_eq!(sanitize_streaming_tail(balanced), balanced);
}

#[test]
fn find_hits_matches_tool_and_thinking_steps() {
    let msgs = vec![
        Msg::User {
            text: "Oi".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Thinking {
            text: "analisando token especial".into(),
            at_ms: 2,
        },
        Msg::Tool {
            id: "t1".into(),
            name: "Bash".into(),
            input: r#"{"command":"cargo test"}"#.into(),
            output: Some("falha em parser_id".into()),
            is_error: false,
            started_ms: 3,
            ended_ms: 4,
        },
        Msg::Assistant {
            text: "Concluído".into(),
        },
    ];
    assert_eq!(find_hits(&msgs, "token"), vec![1]);
    assert_eq!(find_hits(&msgs, "cargo"), vec![2]);
    assert_eq!(find_hits(&msgs, "parser_id"), vec![2]);
}

#[test]
fn turn_layout_sync_with_facts_updates_turn_meta_incrementally() {
    let mut layout = TurnLayout::default();
    let mut msgs = vec![
        Msg::User {
            text: "Turno um".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Tool {
            id: "e1".into(),
            name: "Edit".into(),
            input: r#"{"file_path":"src/a.rs"}"#.into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 1,
            ended_ms: 2,
        },
        Msg::Assistant {
            text: "Feito turno 1.".into(),
        },
        Msg::User {
            text: "Turno dois".into(),
            at_ms: 3,
            model: String::new(),
        },
        Msg::Tool {
            id: "e2".into(),
            name: "Edit".into(),
            input: r#"{"file_path":"src/b.rs"}"#.into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 3,
            ended_ms: 4,
        },
    ];
    let key = TurnKey::default();
    let mut visited = Vec::new();
    layout.sync_with_facts(&msgs, 1, key, true, |idx, name, input| {
        visited.push(idx);
        std::sync::Arc::new(ToolFacts::read(name, input))
    });
    assert_eq!(visited, vec![1, 4]);
    assert_eq!(layout.meta.len(), 2);
    assert_eq!(layout.meta[0].file_count, 1);

    visited.clear();
    let big_body = format!("# H1\n\n## H2\n\n### H3\n\n{}", "conteúdo ".repeat(200));
    msgs.push(Msg::Assistant { text: big_body });
    layout.sync_with_facts(&msgs, 2, key, true, |idx, name, input| {
        visited.push(idx);
        std::sync::Arc::new(ToolFacts::read(name, input))
    });
    assert_eq!(visited, vec![4], "turno anterior não deve ser reescaneado");
    assert_eq!(layout.meta[1].step_count, 1);
    assert_eq!(layout.meta[1].file_count, 1);
    assert_eq!(layout.meta[1].headings.len(), 3);
    assert_eq!(layout.meta[1].reply_preview, "H1");
}

#[test]
fn fork_session_at_turn_copies_slice_and_sets_continued_from() {
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Code);
    if let Some(s) = app.store.session_mut(sid) {
        s.title = "Base".into();
        s.autonomy_override = Some(Autonomy::Plan);
        s.messages = vec![
            Msg::User {
                text: "p1".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Assistant { text: "r1".into() },
            Msg::User {
                text: "p2".into(),
                at_ms: 2,
                model: String::new(),
            },
            Msg::Assistant { text: "r2".into() },
        ];
    }
    app.fork_session_at_turn(sid, 1);
    let forked_sid = app.store.selected_session.expect("nova sessão selecionada");
    assert_ne!(forked_sid, sid);
    let forked = app.store.session(forked_sid).unwrap();
    assert_eq!(forked.messages.len(), 2);
    assert_eq!(forked.autonomy_override, Some(Autonomy::Plan));
    assert_eq!(
        forked.continued_from.as_ref().map(|c| c.session_id),
        Some(sid)
    );
}

#[test]
fn fuzzy_slash_and_mode_stage_completion() {
    assert!(fuzzy_score("compact", "com") > fuzzy_score("compact", "cmp"));
    assert!(fuzzy_score("compact", "cmp").is_some());
    assert!(fuzzy_score("compact", "xyz").is_none());

    let ctx = headless();
    let (mut app, pid, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.comp.skills_index = Some((
        std::env::temp_dir(),
        Instant::now(),
        std::sync::Arc::new(Vec::new()),
    ));
    app.composer = "/cmp".into();
    // U7: sem sessão do Slim aberta, /compact não é sugerido no autocomplete.
    assert!(
        app.composer_menu(&ctx, Some(sid), pid).is_none(),
        "/compact só deve aparecer quando a sessão do Slim já existir"
    );
    if let Some(s) = app.store.session_mut(sid) {
        s.agent_session = Some("sess-cmp".into());
        s.agent_session_kind = Some(AgentKind::Slim);
    }
    assert!(
        matches!(app.composer_menu(&ctx, Some(sid), pid), Some(ComposerMenu::Slash(c)) if c.iter().any(|(n, _)| n == COMPACT_COMMAND))
    );
    app.composer = "/mode pl".into();
    assert!(
        matches!(app.composer_menu(&ctx, Some(sid), pid), Some(ComposerMenu::Slash(c)) if c.len() == 1 && c[0].0 == "/mode plan")
    );
}

#[test]
fn dock_priority_collapses_work_strip_and_context_notice_dismisses() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    app.queued.insert(sid, vec!["primeira tarefa".into()]);
    app.ui_state_mut(sid).tray_open = Some(TrayPart::Queue);

    let _ = run_frame(&ctx, 0.0, |ui| app.work_strip(ui, sid));
    let out_open = run_frame(&ctx, 0.4, |ui| app.work_strip(ui, sid));
    let has_edit_btn = |out: &egui::FullOutput| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .into_iter()
            .flat_map(|u| &u.nodes)
            .any(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some("Voltar esta mensagem para o campo")
            })
    };
    assert!(has_edit_btn(&out_open));

    app.asks.insert(
        sid,
        PendingAsk {
            id: "a1".into(),
            kind: AskKind::Approval,
            text: "Aprovar?".into(),
            options: vec![],
            draft: String::new(),
        },
    );
    let _ = run_frame(&ctx, 0.6, |ui| app.work_strip(ui, sid));
    let out_urgent = run_frame(&ctx, 1.0, |ui| app.work_strip(ui, sid));
    assert!(
        !has_edit_btn(&out_urgent),
        "com ask ativo o corpo da work_strip deve recolher"
    );
    app.asks.remove(&sid);

    if let Some(s) = app.store.session_mut(sid) {
        s.context = (86_000, 100_000);
    }
    let _ = run_frame(&ctx, 1.2, |ui| app.context_notice(ui, sid));
    let out_ctx = run_frame(&ctx, 1.6, |ui| app.context_notice(ui, sid));
    let dismiss_pos = out_ctx
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Dispensar aviso por enquanto")
        })
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        .expect("botão de dispensar aviso de contexto");
    click_at(&ctx, dismiss_pos, 1.7, |ui| app.context_notice(ui, sid));
    assert_eq!(
        app.ui_state(sid).unwrap().context_notice_dismissed,
        Some(86)
    );

    if let Some(s) = app.store.session_mut(sid) {
        s.context = (95_000, 100_000);
    }
    let _ = run_frame(&ctx, 1.8, |ui| app.context_notice(ui, sid));
    let out_crit = run_frame(&ctx, 2.2, |ui| app.context_notice(ui, sid));
    let has_dismiss = out_crit
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Dispensar aviso por enquanto")
        });
    assert!(has_dismiss, "em >=95% o aviso de contexto deve voltar");
}

#[test]
fn granular_queue_body_removes_and_reorders_single_item() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    app.queued
        .insert(sid, vec!["primeira".into(), "segunda".into()]);
    app.ui_state_mut(sid).tray_open = Some(TrayPart::Queue);

    let _ = run_frame(&ctx, 0.0, |ui| app.work_strip(ui, sid));
    let out = run_frame(&ctx, 0.4, |ui| app.work_strip(ui, sid));
    let move_up_pos = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Mover para o topo da fila")
        })
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        .expect("botão Mover para o topo da fila");
    click_at(&ctx, move_up_pos, 0.5, |ui| app.work_strip(ui, sid));
    assert_eq!(
        app.queued.get(&sid).map(Vec::as_slice),
        Some(["segunda".to_string(), "primeira".to_string()].as_slice())
    );

    let out2 = run_frame(&ctx, 0.6, |ui| app.work_strip(ui, sid));
    let rm_pos = out2
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button && n.label() == Some("Remover da fila")
        })
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        .expect("botão Remover da fila");
    click_at(&ctx, rm_pos, 0.7, |ui| app.work_strip(ui, sid));
    assert_eq!(app.queued.get(&sid).map(Vec::len), Some(1));
}

#[test]
fn prompt_history_up_down_preserves_stash_and_resets_on_edit() {
    let ctx = headless();
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    app.store.selected_session = Some(sid);
    app.comp.skills_index = Some((
        std::env::temp_dir(),
        Instant::now(),
        std::sync::Arc::new(Vec::new()),
    ));
    if let Some(s) = app.store.session_mut(sid) {
        s.messages = vec![
            Msg::User {
                text: "primeira".into(),
                at_ms: 1,
                model: String::new(),
            },
            Msg::Assistant { text: "ok".into() },
            Msg::User {
                text: "segunda".into(),
                at_ms: 2,
                model: String::new(),
            },
        ];
    }
    let _ = run_frame(&ctx, 0.0, |ui| {
        ui.memory_mut(|m| m.request_focus(composer_id()));
        app.composer_box(ui, Some(sid));
    });
    app.composer = "rascunho".into();
    let key_ev = |key: Key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let press_key = |app: &mut App, t: f64, ev: egui::Event| {
        let mut out = ctx.run_ui(input(t, vec![ev]), |ui| app.composer_box(ui, Some(sid)));
        out.textures_delta.clear();
    };
    press_key(&mut app, 0.05, key_ev(Key::ArrowUp));
    assert_eq!(app.composer, "segunda");
    assert_eq!(app.comp.history_stash, "rascunho");
    assert_eq!(app.comp.history_idx, Some(1));

    press_key(&mut app, 0.10, key_ev(Key::ArrowUp));
    assert_eq!(app.composer, "primeira");
    assert_eq!(app.comp.history_idx, Some(0));

    press_key(&mut app, 0.15, key_ev(Key::ArrowDown));
    assert_eq!(app.composer, "segunda");
    press_key(&mut app, 0.20, key_ev(Key::ArrowDown));
    assert_eq!(app.composer, "rascunho");
    assert_eq!(app.comp.history_idx, None);

    press_key(&mut app, 0.25, key_ev(Key::ArrowUp));
    assert_eq!(app.comp.history_idx, Some(1));
    press_key(&mut app, 0.30, egui::Event::Text("!".into()));
    assert_eq!(app.comp.history_idx, None);
}

#[test]
fn toast_anchors_above_unified_tray_rect() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, _, _) = app_with(AgentKind::Mock, Autonomy::Edit);
    app.comp.rect = Some(egui::Rect::from_min_max(
        egui::pos2(100.0, 500.0),
        egui::pos2(600.0, 560.0),
    ));
    app.comp.tray_rect = Some(egui::Rect::from_min_max(
        egui::pos2(100.0, 420.0),
        egui::pos2(600.0, 560.0),
    ));
    app.toast("Salvo acima da bandeja");
    let _ = run_frame(&ctx, 0.0, |ui| {
        app.draw_toasts(ui.ctx());
    });
    let out = run_frame(&ctx, 0.3, |ui| {
        app.draw_toasts(ui.ctx());
    });
    let max_y = out
        .platform_output
        .accesskit_update
        .as_ref()
        .into_iter()
        .flat_map(|u| &u.nodes)
        .filter_map(|(_, n)| n.bounds())
        .map(|b| b.y1 as f32)
        .fold(0.0f32, f32::max);
    assert!(
        max_y > 0.0 && max_y <= 420.0 - 8.0,
        "toast deve ficar acima de tray_rect (y <= 412), obteve {max_y}"
    );
}

#[test]
fn duration_tokens_and_exit_codes_normalize_to_portuguese() {
    assert_eq!(
        crate::fmt::parse_duration_token("776ms"),
        Some((None, "776 ms".into()))
    );
    assert_eq!(
        crate::fmt::parse_duration_token("38s"),
        Some((Some(38), "38 s".into()))
    );
    assert_eq!(
        crate::fmt::parse_duration_token("1m 12s"),
        Some((Some(72), "1 min 12 s".into()))
    );
    assert_eq!(
        crate::fmt::parse_duration_token("2m"),
        Some((Some(120), "2 min".into()))
    );
    assert_eq!(
        crate::fmt::parse_duration_token("1,2 s"),
        Some((None, "1,2 s".into()))
    );
    assert_eq!(crate::fmt::format_exit_code("exit 2"), "código 2");
    assert_eq!(crate::fmt::format_exit_code("código 7"), "código 7");

    let j = job_notice("shell-15 · falhou · código 2 · 1m 12s").expect("parse job");
    assert_eq!(j.id, "shell-15");
    assert!(j.failed);
    assert_eq!(j.exit_code.as_deref(), Some("código 2"));
    assert_eq!(j.duration.as_deref(), Some("1 min 12 s"));
}

#[test]
fn turn_work_bridge_unifies_autowake_without_swallowing_final_status() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, pid, _) = app_with(AgentKind::Mock, Autonomy::Edit);
    let sid = app.store.add_session(pid);
    app.store.selected_session = Some(sid);
    let msgs = vec![
        Msg::User {
            text: "rode os testes".into(),
            at_ms: 1000,
            model: String::new(),
        },
        Msg::Tool {
            id: "t1".into(),
            name: "Read".into(),
            input: r#"{"file_path":"a.rs"}"#.into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 1000,
            ended_ms: 2000,
        },
        Msg::Status {
            text: "Concluído".into(),
            is_error: false,
            at_ms: 2100,
        },
        Msg::Status {
            text: "shell-13 · cancelado · 38s".into(),
            is_error: false,
            at_ms: 3000,
        },
        Msg::Status {
            text: "Um comando em segundo plano terminou; o Slim continuou.".into(),
            is_error: false,
            at_ms: 3100,
        },
        Msg::Tool {
            id: "t2".into(),
            name: "Edit".into(),
            input: r#"{"file_path":"a.rs"}"#.into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: 4000,
            ended_ms: 5000,
        },
        Msg::Assistant {
            text: "Pronto".into(),
        },
        Msg::Status {
            text: "Concluído".into(),
            is_error: false,
            at_ms: 5100,
        },
    ];
    assert!(super::transcript::is_turn_work_bridge(&msgs, 2));
    assert!(!super::transcript::is_turn_work_bridge(&msgs, 3));
    assert!(super::transcript::is_turn_work_bridge(&msgs, 4));
    assert!(!super::transcript::is_turn_work_bridge(&msgs, 7));

    app.store.session_mut(sid).unwrap().messages = msgs;
    let out = run_frame(&ctx, 0.2, |ui| app.transcript(ui, sid));
    let work_headers = out
        .platform_output
        .accesskit_update
        .as_ref()
        .into_iter()
        .flat_map(|u| &u.nodes)
        .filter(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_some_and(|l| l.starts_with("Trabalhou por"))
        })
        .count();
    assert_eq!(
        work_headers, 1,
        "auto-wake intermediário deve formar um único bloco de trabalho"
    );
}

#[test]
fn jobs_part_deduplicates_jobs_already_present_in_timeline() {
    let cwd = std::env::temp_dir().join("slim-test-jobs-dedup");
    let _ = std::fs::remove_dir_all(&cwd);
    let agent_sid = "sess-jobs-dedup";
    crate::slim::demo_jobs_with_ids(
        &cwd,
        agent_sid,
        &[
            ("shell-1", "echo 1", "completed", 1000, Some(0)),
            ("shell-2", "echo 2", "failed", 2000, Some(2)),
        ],
    );
    let mut st = Store::default();
    let pid = st.add_project("p", cwd.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    {
        let s = st.session_mut(sid).unwrap();
        s.agent_session = Some(agent_sid.into());
        s.messages.push(Msg::Status {
            text: "shell-2 · falhou · exit 2 · 2s".into(),
            is_error: false,
            at_ms: 100,
        });
    }
    st.selected_session = Some(sid);
    let app = App::new(st, None, None);
    let (_, part) = app.jobs_part(sid).expect("shell-1 ainda aparece");
    assert_eq!(part.done_all.len(), 1);
    assert_eq!(part.done_all[0].id, "shell-1");
    let _ = std::fs::remove_dir_all(&cwd);
}

#[test]
fn work_header_and_sticky_preserve_summary_before_main_file() {
    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_texts(s, out);
                }
            }
            _ => {}
        }
    }
    let ctx = headless();
    let out = run_frame(&ctx, 0.2, |ui| {
        ui.set_max_width(340.0);
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(340.0, 500.0));
        let hdr = egui::Rect::from_min_max(egui::pos2(0.0, 90.0), egui::pos2(340.0, 114.0));
        let _ = super::timeline_polish::paint_sticky_work_header(
            ui,
            &theme::DARK,
            clip,
            hdr,
            260.0,
            egui::Rangef::new(0.0, 340.0),
            "Trabalhou por 7 min 50 s, 56 passos",
            Some("2 recuperadas"),
            theme::DARK.warning,
            false,
            1.0,
            false,
            super::timeline_polish::StickyExtra {
                main_file: Some("very_long_production_specification_filename.py"),
                bg_pill: Some(("2 cmds · 2º plano", None)),
            },
            Id::unique("sticky-priority-test"),
        );
    });
    let mut texts = Vec::new();
    for cs in &out.shapes {
        collect_texts(&cs.shape, &mut texts);
    }
    assert!(
        texts
            .iter()
            .any(|t| t == "Trabalhou por 7 min 50 s, 56 passos"),
        "título principal não deve ser truncado pelo arquivo à direita: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("very_long_production_specification")),
        "arquivo à direita deve ceder espaço antes de cortar o título: {texts:?}"
    );
}

#[test]
fn composer_tray_unifies_dock_and_composer_with_immediate_tray_rect() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, pid, _) = app_with(AgentKind::Mock, Autonomy::Edit);
    let sid = app.store.add_session(pid);
    app.store.selected_session = Some(sid);
    app.queued.insert(sid, vec!["proxima tarefa".into()]);
    app.composer = "/".into();

    let _ = run_frame(&ctx, 0.2, |ui| {
        ui.add_space(500.0);
        ui.memory_mut(|m| m.request_focus(composer_id()));
        app.composer_tray(ui, Some(sid), true);
    });
    let tray = app.comp.tray_rect.expect("tray_rect definido");
    let rect = app.comp.rect.expect("comp.rect definido");
    assert_eq!(tray, rect, "tray e composer compartilham o mesmo shell");
    let menu = app
        .comp
        .cmd_menu_rect
        .expect("menu slash ancorado já no primeiro frame");
    assert!(
        menu.bottom() <= tray.top(),
        "menu slash ({:?}) deve ancorar acima do shell unificado ({:?})",
        menu,
        tray
    );
}

#[test]
fn long_bubble_animation_protects_user_heights_and_settles_to_idle() {
    let (mut app, sid, dir) = mock_app("long-bubble-idle");
    let ctx = headless();
    ctx.enable_accesskit();
    let long_text: String = (0..30)
        .map(|k| format!("Linha {k} de pedido longo para testar a expansão"))
        .collect::<Vec<_>>()
        .join("\n");
    {
        let s = app.store.session_mut(sid).unwrap();
        s.messages = vec![
            Msg::User {
                text: long_text,
                at_ms: 1000,
                model: String::new(),
            },
            Msg::Assistant {
                text: "Resposta".into(),
            },
        ];
    }
    let long_h_id = Id::unique(("msg-longa-h", sid, 0usize));
    let out0 = run_frame(&ctx, 0.05, |ui| app.transcript(ui, sid));
    let link_pos = out0
        .platform_output
        .accesskit_update
        .as_ref()
        .into_iter()
        .flat_map(|u| &u.nodes)
        .find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Mostrar tudo")))
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        .expect("link Mostrar tudo deve aparecer");
    click_at(&ctx, link_pos, 0.10, |ui| app.transcript(ui, sid));
    // Durante a transição em t=0.14 (0.04s após clique), `eased_height_settled` protege o cache.
    let _ = run_frame(&ctx, 0.14, |ui| app.transcript(ui, sid));
    assert!(
        !eased_height_settled(&ctx, long_h_id),
        "durante expansão da bolha longa a altura não pode estar assentada"
    );
    // Após concluir `MOTION_MOVE` (t=0.50), estabiliza e em repouso total para `frame` retorna delays vazios.
    for k in 0..4 + theme::WARM_GLYPH_STEPS {
        let mut out = ctx.run_ui(input(0.50 + k as f64 * 0.1, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    assert!(eased_height_settled(&ctx, long_h_id));
    let idle_delays = repaint_delays(&ctx, || {
        let mut out = ctx.run_ui(input(5.0, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    });
    assert!(
        idle_delays.is_empty(),
        "após assentar animações, janela em repouso não deve pedir repaints: {idle_delays:?}"
    );
    app.store.settings.reduce_motion = true;
    let mut out = ctx.run_ui(input(5.2, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    let reduced_delay = out.viewport_output.values().next().map(|v| v.repaint_delay);
    assert_eq!(reduced_delay, Some(Duration::MAX));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn modal_moves_and_restores_focus_on_open_and_close() {
    let (mut app, sid, dir) = mock_app("modal-focus-restore");
    let ctx = headless();
    ctx.enable_accesskit();

    let mut out0 = ctx.run_ui(input(0.05, vec![]), |ui| app.frame(ui));
    out0.textures_delta.clear();
    ctx.memory_mut(|m| m.request_focus(composer_id()));
    let mut out1 = ctx.run_ui(input(0.10, vec![]), |ui| app.frame(ui));
    out1.textures_delta.clear();
    assert_eq!(ctx.memory(|m| m.focused()), Some(composer_id()));

    app.open_new_project();
    let mut out2 = ctx.run_ui(input(0.15, vec![]), |ui| app.frame(ui));
    out2.textures_delta.clear();
    let in_modal = ctx.memory(|m| m.focused());
    assert!(
        in_modal.is_some() && in_modal != Some(composer_id()),
        "NewProject deve mover o foco para dentro do diálogo: {in_modal:?}"
    );

    // Fechar com Esc deve devolver o foco para o composer.
    let mut out3 = ctx.run_ui(
        input(0.20, vec![key_ev(Key::Escape, egui::Modifiers::NONE)]),
        |ui| app.frame(ui),
    );
    out3.textures_delta.clear();
    assert!(app.dlg.dialog.is_none());
    assert_eq!(ctx.memory(|m| m.focused()), Some(composer_id()));

    // DeleteSession deve focar o botão seguro "Cancelar".
    app.dlg.dialog = Some(Dialog::DeleteSession { id: sid });
    let mut out4 = ctx.run_ui(input(0.35, vec![]), |ui| app.frame(ui));
    out4.textures_delta.clear();
    let cancel_node = out4
        .platform_output
        .accesskit_update
        .as_ref()
        .into_iter()
        .flat_map(|u| &u.nodes)
        .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Cancelar"))
        .map(|(nid, _)| *nid)
        .expect("botão Cancelar em DeleteSession");
    let focused_id = ctx
        .memory(|m| m.focused())
        .expect("foco dentro de DeleteSession");
    assert_eq!(focused_id.accesskit_id(), cancel_node);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn segmented_preserves_semantic_warning_icon_color() {
    let ctx = headless();
    let p = theme::DARK;
    let items = [
        ("Editar", Some(mode_icon(Autonomy::Edit, &p))),
        ("Acesso total", Some(mode_icon(Autonomy::Full, &p))),
    ];
    let mut out = ctx.run_ui(input(0.05, vec![]), |ui| {
        let w = seg_fit_width(ui, &items);
        segmented(ui, &p, Id::unique("seg-warn-test"), w, &items, 1);
    });
    out.textures_delta.clear();

    fn has_color(shape: &egui::Shape, want: Color32) -> bool {
        match shape {
            egui::Shape::Text(t) => {
                t.override_text_color == Some(want)
                    || t.galley.job.sections.iter().any(|s| s.format.color == want)
            }
            egui::Shape::Rect(r) => r.stroke.color == want || r.fill == want,
            egui::Shape::Path(p) => {
                p.stroke.color == eframe::epaint::ColorMode::Solid(want) || p.fill == want
            }
            egui::Shape::LineSegment { stroke, .. } => stroke.color == want,
            egui::Shape::Circle(c) => c.stroke.color == want || c.fill == want,
            egui::Shape::Vec(v) => v.iter().any(|s| has_color(s, want)),
            _ => false,
        }
    }

    assert!(
        out.shapes.iter().any(|c| has_color(&c.shape, p.warning)),
        "segmented_sized deve preservar p.warning do cadeado de Acesso total"
    );
}

#[test]
fn sidebar_unread_keeps_time_and_title_gap() {
    let (mut app, sid, dir) = mock_app("sidebar-unread-gap");
    let now = store::now_ms();
    {
        let s = app.store.session_mut(sid).unwrap();
        s.title = "Título suficientemente longo para precisar de reticências na sidebar".into();
        s.unread = true;
        s.created_ms = now.saturating_sub(5 * 60_000);
        s.updated_ms = now.saturating_sub(5 * 60_000);
    }
    app.store.settings.two_line_rows = false;
    let ctx = headless();
    let mut out = ctx.run_ui(input(0.05, vec![]), |ui| {
        ui.set_width(250.0);
        app.session_row(ui, sid, now);
    });
    out.textures_delta.clear();

    let mut texts: Vec<(String, egui::Rect)> = Vec::new();
    let mut info_dot: Option<egui::Pos2> = None;
    fn walk(
        shape: &egui::Shape,
        info: Color32,
        texts: &mut Vec<(String, egui::Rect)>,
        info_dot: &mut Option<egui::Pos2>,
    ) {
        match shape {
            egui::Shape::Text(t) => {
                texts.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
            }
            egui::Shape::Circle(c) if c.fill == info => {
                *info_dot = Some(c.center);
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, info, texts, info_dot);
                }
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        walk(&cs.shape, app.theme.palette.info, &mut texts, &mut info_dot);
    }
    let time = texts
        .iter()
        .find(|(t, _)| t == "5m")
        .map(|(_, r)| *r)
        .expect("horário 5m visível em sessão não lida");
    let title = texts
        .iter()
        .find(|(t, _)| t.starts_with("Título"))
        .map(|(_, r)| *r)
        .expect("título da sessão");
    let dot = info_dot.expect("ponto azul de não lida");
    assert!(
        dot.x < time.left(),
        "ponto azul deve ficar à esquerda do horário"
    );
    assert!(
        dot.x - 3.5 - title.right() >= 6.0 && time.left() - title.right() >= 18.0,
        "folga insuficiente entre título ({title:?}), ponto ({dot:?}) e horário ({time:?})"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn anthropic_fast_mode_toggle_lives_in_providers() {
    let (mut app, _, dir) = mock_app("anthropic-fast-providers");
    app.use_demo_accounts();
    app.open_settings();
    app.dlg.settings_tab = SettingsTab::General;
    let ctx = headless();
    ctx.enable_accesskit();

    let find_switch = |out: &egui::FullOutput| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .into_iter()
            .flat_map(|u| &u.nodes)
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::CheckBox
                    && n.label() == Some("Fast Mode (2× custo)")
            })
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
    };

    let out_gen = run_frame(&ctx, 0.05, |ui| app.dialogs(ui.ctx()));
    assert!(
        find_switch(&out_gen).is_none(),
        "Fast Mode não deve ficar em Geral → Conversa"
    );

    app.dlg.settings_tab = SettingsTab::Providers;
    let _ = run_frame(&ctx, 0.30, |ui| app.dialogs(ui.ctx()));
    let out_prov = run_frame(&ctx, 0.60, |ui| app.dialogs(ui.ctx()));
    let sw_pos = find_switch(&out_prov).expect("switch Fast Mode (2× custo) em Provedores");
    assert!(!app.store.settings.anthropic_fast);
    click_at(&ctx, sw_pos, 0.65, |ui| app.dialogs(ui.ctx()));
    assert!(
        app.store.settings.anthropic_fast,
        "clicar no switch em Provedores deve habilitar anthropic_fast"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn context_notice_dismiss_works_at_or_above_95_pct() {
    let ctx = headless();
    ctx.enable_accesskit();
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    if let Some(s) = app.store.session_mut(sid) {
        s.context = (95_000, 100_000);
    }
    let _ = run_frame(&ctx, 0.0, |ui| app.context_notice(ui, sid));
    let out = run_frame(&ctx, 0.5, |ui| app.context_notice(ui, sid));
    let dismiss_pos = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Dispensar aviso por enquanto")
        })
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        .expect("botão de dispensar em 95%");
    click_at(&ctx, dismiss_pos, 0.6, |ui| app.context_notice(ui, sid));
    assert_eq!(
        app.ui_state(sid).unwrap().context_notice_dismissed,
        Some(95)
    );
    let _ = run_frame(&ctx, 0.7, |ui| app.context_notice(ui, sid));
    let after = run_frame(&ctx, 1.2, |ui| app.context_notice(ui, sid));
    let still_shown = after
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label() == Some("Dispensar aviso por enquanto")
        });
    assert!(
        !still_shown,
        "clicar em ✕ em >=95% deve dispensar o aviso em vez de reabrir no frame seguinte"
    );
}

#[test]
fn context_pct_guards_zero_window_and_auto_compact_pct_matches_core() {
    assert_eq!(context_pct(100, 0), 0);
    assert_eq!(auto_compact_pct(0), 0);
    assert_eq!(auto_compact_pct(200_000), 92);
    assert_eq!(auto_compact_pct(1_000_000), 80);
}

#[test]
fn handoff_bundle_expands_tail_budget_when_checkpoint_is_stale() {
    let (mut app, _, sid) = app_with(AgentKind::Mock, Autonomy::Edit);
    if let Some(s) = app.store.session_mut(sid) {
        for idx in 0..8 {
            s.messages.push(Msg::User {
                text: format!("pergunta-{idx}: {}", "a".repeat(900)),
                at_ms: 0,
                model: String::new(),
            });
            s.messages.push(Msg::Assistant {
                text: format!("resposta-{idx}: {}", "b".repeat(900)),
            });
        }
    }
    let session = app.store.session(sid).unwrap();
    let stale_cp = crate::slim::SessionHandoffSummary {
        summary: "## Goal\nOld summary".into(),
        read_files: vec![],
        modified_files: vec![],
        is_speculative: false,
        entries_after: 10,
    };
    let expanded = handoff_bundle_with_checkpoint(session, Some(&stale_cp));
    assert!(
        expanded.summary.len() > 6_000,
        "checkpoint antigo com vários turnos seguintes deve preservar >3200 bytes de cauda: {} bytes",
        expanded.summary.len()
    );
    assert!(expanded.summary.contains("pergunta-3"));

    let fresh_spec_cp = crate::slim::SessionHandoffSummary {
        is_speculative: true,
        ..stale_cp
    };
    let compact = handoff_bundle_with_checkpoint(session, Some(&fresh_spec_cp));
    assert!(
        compact.summary.len() < 3_600,
        "checkpoint especulativo recente mantém cauda enxuta (~3200 bytes): {} bytes",
        compact.summary.len()
    );
}

#[test]
fn model_switch_syncs_live_context_and_respects_session_override() {
    let (mut app, s_proj, dir) = mock_app("model-switch-live-ctx");
    app.store.projects[0].agent = AgentKind::Slim;
    let pid = app.store.projects[0].id;
    app.store.selected_session = Some(s_proj);
    let agent_sid = format!("live-win-sync-{}", std::process::id());
    let cwd = app.run_cwd(app.store.session(s_proj).unwrap()).unwrap();
    if let Some(s) = app.store.session_mut(s_proj) {
        s.agent_session = Some(agent_sid.clone());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (450_000, 1_000_000);
    }
    crate::slim::update_live_context_window(&cwd, &agent_sid, "", "", 1_000_000);
    crate::slim::record_test_weighted_usage(&cwd, &agent_sid, 1_000);

    let note = app.sync_session_context_window(
        pid,
        Some(slim_tui::api::LoginProvider::OpenAiCodex),
        "gpt-5.6-luna",
    );
    let codex_win = model_context_window(
        Some(slim_tui::api::LoginProvider::OpenAiCodex),
        "gpt-5.6-luna",
    )
    .expect("gpt-5.6-luna window");
    assert_eq!(app.store.session(s_proj).unwrap().context.1, codex_win);
    assert_eq!(
        crate::slim::context_telemetry_snapshot(&cwd, &agent_sid)
            .unwrap()
            .context_window_tokens,
        codex_win
    );
    assert_eq!(note.is_some(), 450_000 > codex_win);

    // Sessão com model_override não deve ser sobrescrita ao trocar o modelo do projeto.
    let s_ovr = app.store.add_session(pid);
    app.store.selected_session = Some(s_ovr);
    if let Some(s) = app.store.session_mut(s_ovr) {
        s.model_override = Some("claude-opus-4-6".into());
        s.context = (150_000, 200_000);
    }
    let ovr_note = app.sync_session_context_window(
        pid,
        Some(slim_tui::api::LoginProvider::OpenAiCodex),
        "gpt-5.6-luna",
    );
    assert!(ovr_note.is_none());
    assert_eq!(app.store.session(s_ovr).unwrap().context.1, 200_000);

    crate::slim::clear_test_live_context(&cwd, &agent_sid);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn prewarm_request_for_project_covers_new_antigravity_draft_chats() {
    let (mut app, _sid, dir) = mock_app("prewarm-draft");
    let pid = app.store.projects[0].id;
    if let Some(p) = app.store.project_mut(pid) {
        p.agent = AgentKind::Slim;
        p.provider = "antigravity-cli".into();
        p.model = "gemini-4-neon".into();
        p.effort = "low".into();
    }
    app.accounts.offline = false;
    app.accounts.active = Some(slim_tui::api::LoginProvider::AntigravityCli);
    app.accounts.connected.fill(true);
    app.new_session_in(pid);
    assert!(app.store.selected_session.is_none());

    let req = app
        .prewarm_request_for_project(pid)
        .expect("draft new chat must build a prewarm request");
    assert_eq!(req.provider, "antigravity-cli");
    assert_eq!(req.model, "gemini-4-neon");
    assert_eq!(req.effort, "low");
    assert_eq!(req.cwd, dir);
    assert!(req.resume.is_none());

    app.accounts.offline = true;
    assert!(app.prewarm_request_for_project(pid).is_none());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn devin_fusion_models_are_filtered_from_catalog_and_migrated_on_load() {
    use slim_tui::api::{DevinCatalogSource, LoginProvider, OpenCodeModelView, UiEvent};

    let mut accounts = crate::accounts::Accounts::new(true);
    accounts.apply(UiEvent::DevinCatalogLoaded {
        models: vec![
            OpenCodeModelView {
                id: "swe-2-1".into(),
                name: "SWE-2.1".into(),
                context_window_tokens: 262_000,
                max_output_tokens: 64_000,
                accepts_images: false,
                reasoning_levels: vec![],
            },
            OpenCodeModelView {
                id: "fusion-swe-2-fast-sidekick-a".into(),
                name: "Fusion SWE-2".into(),
                context_window_tokens: 262_000,
                max_output_tokens: 64_000,
                accepts_images: false,
                reasoning_levels: vec![],
            },
        ],
        source: DevinCatalogSource::Live,
    });
    let cat = accounts
        .catalog(LoginProvider::Devin)
        .expect("devin catalog");
    assert_eq!(cat.models.len(), 1);
    assert_eq!(cat.models[0].id, "swe-2-1");

    // Store::load migrates legacy fusion-* project models and session overrides cleanly.
    let dir = std::env::temp_dir().join(format!(
        "slim-desktop-fusion-migrate-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state_path = dir.join("state.json");
    let mut store = Store::default();
    let pid = store.add_project("DevinProj", dir.clone(), AgentKind::Slim, Autonomy::Full);
    if let Some(p) = store.project_mut(pid) {
        p.provider = "devin".into();
        p.model = "fusion-swe-2-fast-sidekick-a".into();
        p.effort = "high".into();
    }
    let sid = store.add_session(pid);
    if let Some(s) = store.session_mut(sid) {
        s.model_override = Some("fusion-opus-sidekick-mini".into());
    }
    crate::store::save(&state_path, &store).unwrap();

    let (loaded, _) = crate::store::load(&state_path);
    let proj = loaded.project(pid).expect("project");
    assert_eq!(proj.provider, "devin");
    assert!(proj.model.is_empty(), "legacy fusion model must be cleared");
    assert!(proj.effort.is_empty(), "legacy effort must be cleared");
    assert!(
        loaded.session(sid).unwrap().model_override.is_none(),
        "legacy fusion session override must be cleared"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn composer_renders_context_allocation_chip_below_fifty_percent_next_to_model() {
    use slim_tui::api::LoginProvider;

    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, sid, dir) = mock_app("composer-ctx-chip");
    let pid = app.store.projects[0].id;
    app.accounts.connected[crate::accounts::index(LoginProvider::Anthropic)] = true;
    app.accounts.active = Some(LoginProvider::Anthropic);
    if let Some(p) = app.store.project_mut(pid) {
        p.agent = AgentKind::Slim;
        p.provider = "anthropic".into();
        p.model = "claude-sonnet-4-6".into();
    }
    if let Some(s) = app.store.session_mut(sid) {
        s.context = (24_000, 200_000); // 12% — previously hidden by CTX_RING_FROM = 50
    }
    app.store.selected_session = Some(sid);

    let out = run_frame(&ctx, 0.0, |ui| {
        ui.set_max_width(900.0);
        app.composer_box(ui, Some(sid));
    });
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let ctx_node = update
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label()
                    .is_some_and(|l| l.starts_with("Alocação de contexto: 12%"))
        })
        .expect("context allocation chip must render in composer even below 50%");
    let model_node = update
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_some_and(|l| l.contains("Sonnet 4.6"))
        })
        .expect("model chip must render in composer");
    let ctx_b = ctx_node.1.bounds().expect("ctx bounds");
    let model_b = model_node.1.bounds().expect("model bounds");
    // Same row, immediately adjacent to the right of the model chip.
    assert!((ctx_b.y0 - model_b.y0).abs() <= 4.0);
    assert!(
        ctx_b.x0 >= model_b.x1 - 1.0 && ctx_b.x0 - model_b.x1 <= 16.0,
        "context chip must sit right next to model chip: model={model_b:?}, ctx={ctx_b:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stall_watchdog_respects_thinking_code_generation_batch_ordering_and_retry_wait() {
    let (mut app, sid, dir) = mock_app("stall-phases");
    app.store.selected_session = Some(sid);
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);

    // 1. Batch ordering: TextDelta followed by Activity(PreparingTool) in the same drain
    //    must keep the newer Activity instead of wiping it.
    tx.send(AgentEvent::TextDelta("Vou escrever o código.".into()))
        .unwrap();
    tx.send(AgentEvent::Activity(
        "Preparando ferramenta · write · 4,2 KB".into(),
    ))
    .unwrap();
    app.pump();
    assert_eq!(
        app.activity.get(&sid).map(String::as_str),
        Some("Preparando ferramenta · write · 4,2 KB"),
        "newer Activity after TextDelta in same drain must survive"
    );

    // 2. Doing::of must prefer the live preparing phase over stale Msg::Assistant.
    let doing = app.doing_now(sid);
    assert_eq!(
        doing.label().as_deref(),
        Some("Escrevendo arquivo · 4,2 KB")
    );
    assert_eq!(doing.stall_threshold_s(), 90.0);

    // Helper: place a watch `age_s` seconds in the past with 1s ticks (no sleep gap).
    let set_watch_age = |app: &mut App, age_s: f64| {
        let now = app.now_s();
        let start = now - age_s;
        let mut w = crate::watchdog::Watch::new(start);
        let mut t = start + 1.0;
        while t <= now - 1.0 {
            w.tick(t, false);
            t += 1.0;
        }
        app.watch.insert(sid, w);
    };

    // At 45 s while generating a file/code, the watchdog must NOT falsely warn.
    set_watch_age(&mut app, 45.0);
    app.tick_watch(true);
    assert!(
        !app.watch[&sid].prompt_open(),
        "45 s generating file must not trigger false stall prompt"
    );
    // Past 90 s, it warns with accurate file-writing copy.
    set_watch_age(&mut app, 95.0);
    app.tick_watch(true);
    assert!(app.watch[&sid].prompt_open());
    assert_eq!(
        app.doing_now(sid).stall_copy("1m 35s").0,
        "Escrevendo arquivo · 4,2 KB há 1m 35s (sem novos bytes)"
    );

    // 3. While actively Thinking (Msg::Thinking), threshold is 90 s and copy says "Pensando".
    tx.send(AgentEvent::Thinking("analisando arquitetura".into()))
        .unwrap();
    app.pump();
    assert_eq!(app.doing_now(sid).label().as_deref(), Some("Pensando"));
    assert_eq!(app.doing_now(sid).stall_threshold_s(), 90.0);
    set_watch_age(&mut app, 50.0);
    app.tick_watch(true);
    assert!(
        !app.watch[&sid].prompt_open(),
        "50 s thinking must not trigger false stall prompt"
    );
    set_watch_age(&mut app, 95.0);
    app.tick_watch(true);
    assert!(app.watch[&sid].prompt_open());
    assert_eq!(
        app.doing_now(sid).stall_copy("1m 35s").0,
        "Pensando há 1m 35s (sem novos trechos)"
    );

    // 4. RetryWait(45_000) defers the watchdog so scheduled backoff never triggers a stall notice.
    tx.send(AgentEvent::Activity(
        "Aguardando nova tentativa em 45 s".into(),
    ))
    .unwrap();
    tx.send(AgentEvent::RetryWait(45_000)).unwrap();
    app.pump();
    assert!(
        !app.watch[&sid].prompt_open(),
        "RetryWait must close any open stall prompt"
    );
    let now = app.now_s();
    assert!(
        !app.watch
            .get_mut(&sid)
            .unwrap()
            .tick_with_threshold(now + 40.0, true, 30.0),
        "watchdog must stay deferred during scheduled retry wait"
    );

    if let Some(h) = app.runs.remove(&sid) {
        h.stop();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn context_tab_memory_remove_button_is_compact_and_never_overlaps_long_commands() {
    let (mut app, _pid, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.store.selected_session = Some(sid);
    if let Some(s) = app.store.session_mut(sid) {
        s.context = (42_000, 1_000_000);
    }
    let cwd = app.store.session(sid).and_then(|s| app.run_cwd(s)).unwrap();
    app.ws.memory.cache = Some((
        cwd.clone(),
        Instant::now(),
        std::sync::Arc::from(vec![slim_core::memory::MemoryEntry {
            id: "mem-long".into(),
            kind: slim_core::memory::MemoryKind::Command,
            text: "/opt/homebrew/bin/psql -d artex_test_db -c \"SELECT count(*) AS exemption_log_rows FROM target_events_very_long_table_name\"".into(),
            source: slim_core::memory::MemorySource::User,
            updated_at_ms: 1,
            hits: 1,
        }]),
    ));
    let ctx = headless();
    ctx.enable_accesskit();
    let out = run_frame(&ctx, 0.2, |ui| {
        ui.set_max_width(340.0);
        app.context_tab(ui);
    });
    let update = out
        .platform_output
        .accesskit_update
        .expect("accesskit context_tab");
    let remove_btn = update
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == egui::accesskit::Role::Button && n.label() == Some("Remover memória")
        })
        .and_then(|(_, n)| n.bounds())
        .expect("botão Remover memória");
    let btn_w = remove_btn.x1 - remove_btn.x0;
    assert!(
        btn_w <= 32.0,
        "botão Remover memória deve ser compacto (somente ícone), não texto largo sobreposto: {btn_w}"
    );
    let compact_exists = update.nodes.iter().any(|(_, n)| {
        n.role() == egui::accesskit::Role::Button
            && n.label() == Some("Compactar conversa (/compact)")
    });
    assert!(
        compact_exists,
        "botão Compactar conversa (/compact) deve permanecer acessível"
    );
}

#[test]
fn ws_tab_enter_glides_directionally_and_honors_reduce_motion() {
    let ctx = headless();
    let probe = |t: f64, tab: usize| {
        let mut got = (0.0, 0.0);
        ctx.run_ui(input(t, Vec::new()), |ui| {
            let x0 = ui.available_rect_before_wrap().left();
            got = ws_tab_enter(ui, Id::unique("ws-abas"), tab, |ui| {
                (ui.opacity(), ui.max_rect().left() - x0)
            });
        })
        .textures_delta
        .clear();
        got
    };
    assert_eq!(probe(0.0, 0), (1.0, 0.0));
    let (o1, dx1) = probe(1.0, 2);
    assert!(
        (o1 - 0.35).abs() < 0.02 && (dx1 - 10.0).abs() < 0.02,
        "{o1} {dx1}"
    );
    assert_eq!(probe(2.0, 2), (1.0, 0.0));
    let (o2, dx2) = probe(3.0, 0);
    assert!(
        (o2 - 0.35).abs() < 0.02 && (dx2 + 10.0).abs() < 0.02,
        "{o2} {dx2}"
    );

    set_temp(&ctx, reduce_motion_id(), true);
    assert_eq!(
        probe(4.0, 3),
        (1.0, 0.0),
        "reduce_motion deve cancelar o deslize"
    );
}

#[test]
fn guard_close_awake_busy_and_sync_weighted_reset_behave_correctly() {
    let dir = crate::util::TestDir::new("subagent-guard-close-sync");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.session_mut(sid).unwrap().agent_session = Some("guard-sub-sess".into());
    st.session_mut(sid).unwrap().swarm = Some(store::SwarmLink::new(
        "sw-reset",
        "worker",
        crate::swarm::roster::Role::Worker,
    ));
    let mut app = App::new(st, None, None);

    // 1. Subagente ativo mantém awake_busy() == true e bloqueia fechamento com contagem real.
    let sub = crate::slim::SubagentInfo {
        id: "sa-live".into(),
        role: "Auditar".into(),
        prompt_summary: String::new(),
        mode: slim_core::OperatingMode::Auto,
        status: crate::slim::SubagentStatus::Running,
        activity: "rodando".into(),
        steps: Vec::new(),
        live_text: String::new(),
        thinking: false,
        live_thinking: String::new(),
        result: None,
        error: None,
        elapsed_ms: 1_000,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        provider: None,
        model: None,
        model_tier: Default::default(),
        worktree_path: None,
        pending_steers: 0,
        queued_messages: 0,
        uncached_input_tokens: 0,
        reasoning_tokens: 0,
        turns_used: 1,
        max_turns: 40,
        total_steps: 0,
        update_seq: 1,
        tool_call_id: None,
    };
    crate::slim::demo_live_subagents(dir.path(), "guard-sub-sess", vec![sub]);
    assert!(crate::slim::running_subagents() >= 1);
    let ctx = headless();
    let mut close_in = input(0.05, Vec::new());
    close_in
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let mut out = ctx.run_ui(close_in, |ui| app.guard_close(ui.ctx()));
    out.textures_delta.clear();
    assert!(
        matches!(app.dlg.dialog, Some(Dialog::CloseApp { subagents, .. }) if subagents >= 1),
        "guard_close must open CloseApp dialog counting active subagents"
    );
    crate::slim::demo_live_subagents(dir.path(), "guard-sub-sess", Vec::new());

    // 2. `sync_weighted_tokens` com live == 0 reseta `live_weighted_synced` para não descartar
    //    tokens depois que o motor reiniciar.
    app.store.session_mut(sid).unwrap().agent_session_kind = Some(AgentKind::Slim);
    app.ui_state_mut(sid).live_weighted_synced = 5_000;
    app.sync_weighted_tokens(sid);
    assert_eq!(app.ui_state(sid).unwrap().live_weighted_synced, 0);
    crate::slim::record_test_weighted_usage(dir.path(), "guard-sub-sess", 1_000);
    app.sync_weighted_tokens(sid);
    assert_eq!(app.store.session(sid).unwrap().weighted_tokens, 1_000);
    assert_eq!(app.ui_state(sid).unwrap().live_weighted_synced, 1_000);
    crate::slim::clear_test_live_context(dir.path(), "guard-sub-sess");
}

#[test]
fn active_swarm_keep_alive_targets_skips_done_or_idle_and_includes_siblings_when_busy() {
    let dir = crate::util::TestDir::new("swarm-keep-alive-targets");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let coord_sid = st.add_session(pid);
    st.selected_session = Some(coord_sid);
    let mut app = App::new(st, None, None);
    let swarm_root = dir.join("swarms");
    let swarm_id = app.demo_swarm(swarm_root, "board").expect("demo swarm");
    for s in &mut app.store.sessions {
        let s = std::sync::Arc::make_mut(s);
        if s.swarm.as_ref().is_some_and(|l| l.id == swarm_id) {
            s.agent_session_kind = Some(AgentKind::Slim);
            s.agent_session = Some(format!("slim-{}", s.id));
        }
    }
    // Em `demo_swarm`, `@writer` está rodando (`runs`), então os demais membros ociosos entram.
    let active_targets = app.active_swarm_keep_alive_targets(None);
    assert!(
        !active_targets.is_empty(),
        "active swarm with a busy worker must return idle Slim siblings for keep-alive"
    );

    // Swarm concluído (`is_done()`) nunca deve receber keep-alive.
    {
        let eng = app.swarm.engines.get_mut(&swarm_id).unwrap();
        eng.roster.done_n = eng.roster.head;
    }
    assert!(
        app.active_swarm_keep_alive_targets(None).is_empty(),
        "completed swarm must not emit keep-alive targets"
    );

    // Sem nenhum membro ocupado (`runs` vazio), também não deve enviar pings.
    {
        let eng = app.swarm.engines.get_mut(&swarm_id).unwrap();
        eng.roster.done_n = 0;
    }
    app.runs.clear();
    assert!(
        app.active_swarm_keep_alive_targets(None).is_empty(),
        "fully idle swarm must not emit keep-alive targets"
    );
}

#[test]
fn prompt_audit_command_runs_locally_and_appears_in_slash_menu() {
    let (mut app, sid, dir) = mock_app("prompt-audit-slash");
    std::fs::write(
        dir.join("AGENTS.md"),
        "IMPORTANT: MUST NEVER ALWAYS skip. Double-check your work.\n",
    )
    .unwrap();
    let pid = app.store.session(sid).unwrap().project_id;

    // Autocomplete no menu `/` inclui `/prompt-audit`.
    app.composer = "/prompt".into();
    let ctx = egui::Context::default();
    let menu = app.composer_menu(&ctx, Some(sid), pid);
    assert!(
        matches!(
            menu,
            Some(ComposerMenu::Slash(ref cmds))
                if cmds.iter().any(|(c, _)| c == PROMPT_AUDIT_COMMAND)
        ),
        "menu `/` deve listar /prompt-audit"
    );

    // `/prompt-audit` roda localmente sem abrir turno no agente e publica o relatório.
    assert!(!app.send_inner(sid, "/prompt-audit".into()));
    assert!(!app.busy(sid));
    let msgs = &app.store.session(sid).unwrap().messages;
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            Msg::Status { text, is_error: false, .. }
                if text.contains("AGENTS.md") && text.contains("Ritual genérico")
        )),
        "relatório de auditoria deve aparecer como status na conversa: {msgs:?}"
    );

    // Enquanto roda: modo local atende na hora (`Some(true)`), modo deep segue para fila (`None`).
    assert_eq!(app.command_while_running(sid, "/prompt-audit"), Some(true));
    assert_eq!(app.command_while_running(sid, "/prompt-audit deep"), None);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn error_parts_and_kind_classify_safety_filter_executor_and_long_single_line() {
    assert_eq!(
        error_kind("A response attempt was blocked by content safety filters"),
        ErrorKind::SafetyFilter
    );
    assert_eq!(
        error_kind("This request was blocked by policy"),
        ErrorKind::SafetyFilter
    );
    assert_eq!(error_kind("connection reset"), ErrorKind::Other);

    let safety_raw = "⚠ agent executor error: generating and executing: A response attempt was blocked by content safety filters: This request was blocked by Gemini's filters. Output retries exhausted after 4 attempts";
    let (title, detail) = error_parts(safety_raw);
    assert_eq!(title, "Resposta bloqueada pelo filtro do provedor");
    assert!(detail.contains("content safety filters"));
    assert!(detail.contains("Gemini's filters"));

    let exec_raw = "⚠ agent executor error: generating and executing: failed to dispatch tool";
    let (title, detail) = error_parts(exec_raw);
    assert_eq!(title, "O provedor interrompeu a execução");
    assert_eq!(detail, "generating and executing: failed to dispatch tool");

    let long_utf8 = "Falha inesperada na validação de autenticação com múltiplos parâmetros inválidos: descrição detalhada da operação interrompida no servidor remoto";
    let (title, detail) = error_parts(long_utf8);
    assert_eq!(
        title,
        "Falha inesperada na validação de autenticação com múltiplos parâmetros inválidos"
    );
    assert_eq!(
        detail,
        "descrição detalhada da operação interrompida no servidor remoto"
    );

    let long_tech = "HTTP 502 Bad Gateway ao contatar o endpoint remoto após exceder o limite de tentativas com acentuação válida como ação coração revisão exceção";
    let (title, detail) = error_parts(long_tech);
    assert_eq!(title, "O provedor devolveu um erro");
    assert_eq!(detail, long_tech);

    assert_eq!(error_parts(""), (String::new(), String::new()));
    assert_eq!(error_parts("⚠"), (String::new(), String::new()));
    assert_eq!(
        error_parts("provider error: quota exceeded"),
        (
            "O provedor devolveu um erro".into(),
            "quota exceeded".into()
        )
    );
}

#[test]
fn transcript_hides_legacy_routine_context_prune_and_renders_multiline_status_card() {
    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_texts(s, out);
                }
            }
            _ => {}
        }
    }

    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    app.store.selected_session = Some(sid);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.messages.push(Msg::Status {
            text:
                "Context trimmed to fit the window: masked 2 stale tool outputs (12000 to 64 bytes)"
                    .into(),
            is_error: false,
            at_ms: 1,
        });
        s.messages.push(Msg::Status {
            text: "Auditoria de prompts\nAGENTS.md: 2 avisos\nCLAUDE.md: ok".into(),
            is_error: false,
            at_ms: 2,
        });
    }

    let _ = run_frame(&ctx, 0.0, |ui| app.frame(ui));
    let out = run_frame(&ctx, 0.3, |ui| app.frame(ui));
    let mut painted = Vec::new();
    for cs in &out.shapes {
        collect_texts(&cs.shape, &mut painted);
    }
    let update = out
        .platform_output
        .accesskit_update
        .expect("accesskit update");

    assert!(
        !painted
            .iter()
            .any(|t| t.contains("Context trimmed to fit the window")),
        "legacy routine context prune notice must be hidden from transcript"
    );
    assert!(
        painted.iter().any(|t| t.contains("Auditoria de prompts")),
        "multiline status must render in transcript: {painted:?}"
    );
    assert!(
        update.nodes.iter().any(|(_, n)| {
            n.label() == Some("Copiar") && n.role() == egui::accesskit::Role::Button
        }),
        "multiline status card must expose a Copiar button"
    );
}

#[test]
fn toasts_deduplicate_cap_stack_and_preserve_undo_action() {
    let mut app = App::new(Store::default(), None, None);
    app.toast("Copiado.");
    app.toast("Copiado.");
    assert_eq!(app.toasts.len(), 1, "identical toasts must deduplicate");

    app.toasts.clear();
    let pid = app
        .store
        .add_project("p", std::env::temp_dir(), AgentKind::Slim, Autonomy::Edit);
    let sid = app.store.add_session(pid);

    app.toast_with(
        "Sessão arquivada.",
        ToastIcon::Ok,
        Some(("Desfazer", ToastAction::Unarchive(sid))),
    );
    app.toast("Aviso 1");
    app.toast("Aviso 2");
    app.toast("Aviso 3");
    assert_eq!(app.toasts.len(), 3, "toast stack must cap at 3");
    assert!(
        app.toasts
            .iter()
            .any(|t| t.action == Some(("Desfazer", ToastAction::Unarchive(sid)))),
        "toast with Undo action must be preserved when evicting overflow"
    );

    app.toast("Aviso 4");
    assert_eq!(app.toasts.len(), 3);
    assert!(
        app.toasts
            .iter()
            .any(|t| t.action == Some(("Desfazer", ToastAction::Unarchive(sid)))),
        "Undo toast must remain protected across further info toasts"
    );
}

#[test]
fn modal_save_buttons_disable_when_empty_and_footer_wraps_long_error() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, pid, sid) = app_with(AgentKind::Slim, Autonomy::Edit);

    // 1. RenameSession with blank title disables "Salvar".
    app.dlg.dialog = Some(Dialog::RenameSession {
        id: sid,
        title: "   ".into(),
        focus: false,
    });
    let _ = run_frame(&ctx, 0.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.4, |ui| app.dialogs(ui.ctx()));
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let rename_save = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button)
        .map(|(_, n)| n.is_disabled());
    assert_eq!(
        rename_save,
        Some(true),
        "RenameSession Salvar must be disabled when title is blank"
    );

    // 2. EditProject with empty name/path disables "Salvar".
    app.dlg.dialog = Some(Dialog::EditProject {
        id: pid,
        name: String::new(),
        path: String::new(),
        agent: AgentKind::Slim,
        model: String::new(),
        provider: String::new(),
        autonomy: Autonomy::Edit,
        error: String::new(),
    });
    let _ = run_frame(&ctx, 0.5, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.9, |ui| app.dialogs(ui.ctx()));
    let update = out.platform_output.accesskit_update.expect("accesskit");
    let edit_save = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Salvar") && n.role() == egui::accesskit::Role::Button)
        .map(|(_, n)| n.is_disabled());
    assert_eq!(
        edit_save,
        Some(true),
        "EditProject Salvar must be disabled when name/path are empty"
    );

    // 3. Footer wraps long error without truncating the end.
    fn collect_galleys(shape: &egui::Shape, out: &mut Vec<(String, usize)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.galley.rows.len())),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_galleys(s, out);
                }
            }
            _ => {}
        }
    }
    let long_err = "Não consegui voltar este turno porque o repositório tem alterações pendentes em múltiplos arquivos que conflitam com o ponto de restauração escolhido.";
    app.dlg.dialog = Some(Dialog::RewindTurn {
        sid,
        msg_idx: 0,
        first_seq: 1,
        prompt: "corrigir layout".into(),
        has_checkpoint: true,
        restore_files: true,
        preview: None,
        error: long_err.into(),
    });
    let _ = run_frame(&ctx, 1.0, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 1.4, |ui| app.dialogs(ui.ctx()));
    let mut galleys = Vec::new();
    for cs in &out.shapes {
        collect_galleys(&cs.shape, &mut galleys);
    }
    assert!(
        galleys
            .iter()
            .any(|(t, rows)| t.contains("ponto de restauração escolhido.") && *rows >= 2),
        "footer must wrap long error text into multiple lines without truncating: {galleys:?}"
    );
}

#[test]
fn context_notice_stacks_cleanly_on_narrow_width() {
    let ctx = headless();
    ctx.enable_accesskit();

    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Edit);
    {
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("slim-live-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (170_000, 200_000);
    }

    let narrow = |t: f64| {
        let mut raw = input(t, vec![]);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(360.0, 600.0),
        ));
        raw
    };
    let mut warm = ctx.run_ui(narrow(0.0), |ui| app.context_notice(ui, sid));
    warm.textures_delta.clear();
    let mut out = ctx.run_ui(narrow(0.5), |ui| app.context_notice(ui, sid));
    out.textures_delta.clear();
    let update = out
        .platform_output
        .accesskit_update
        .expect("accesskit update");

    let find_btn = |name: &str| {
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name) && n.role() == egui::accesskit::Role::Button)
            .and_then(|(_, n)| n.bounds())
    };
    let resumir = find_btn("Resumir").expect("Resumir button must render on narrow viewport");
    let fresh = find_btn("Continuar em sessão nova")
        .expect("Continuar em sessão nova button must render on narrow viewport");
    assert!(resumir.x1 > resumir.x0 && fresh.x1 > fresh.x0);
    assert!(
        resumir.x1 <= fresh.x0 + 1.0,
        "stacked buttons must not overlap horizontally: resumir={resumir:?}, fresh={fresh:?}"
    );
    assert!(
        fresh.x1 <= 360.5,
        "stacked buttons must fit within 360px viewport: fresh={fresh:?}"
    );
}

#[test]
fn unified_right_sidebar_surface_picker_opens_and_accepts_single_key_shortcuts() {
    let dir = crate::util::TestDir::new("surface-picker");
    let mut st = Store::default();
    st.settings.reduce_motion = true;
    let pid = st.add_project(
        "P",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = None;

    let ctx = headless();
    ctx.enable_accesskit();
    let mut app = App::new(st, None, None);

    // 1. Em nova sessão (sem sid), ⌘⌥B abre a barra lateral unificada no seletor "Abrir painel".
    assert_eq!(
        app.available_right_surfaces(),
        vec![
            RightSurface::Ws(WsTab::Terminal),
            RightSurface::Ws(WsTab::Files),
            RightSurface::Ws(WsTab::Changes),
        ]
    );
    let key = |k: Key, modifiers: egui::Modifiers| egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let mut out = ctx.run_ui(
        input(
            0.1,
            vec![key(Key::B, egui::Modifiers::COMMAND | egui::Modifiers::ALT)],
        ),
        |ui| app.frame(ui),
    );
    out.textures_delta.clear();
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.tab, None);
    assert!(app.drawn.workspace);

    // 2. Com a sessão selecionada, Contexto entra na lista e tecla única F/D/T abre a superfície.
    app.store.selected_session = Some(sid);
    assert_eq!(
        app.available_right_surfaces(),
        vec![
            RightSurface::Ws(WsTab::Terminal),
            RightSurface::Ws(WsTab::Files),
            RightSurface::Ws(WsTab::Changes),
            RightSurface::Ws(WsTab::Context),
        ]
    );

    let mut out = ctx.run_ui(input(0.2, vec![key(Key::D, egui::Modifiers::NONE)]), |ui| {
        app.frame(ui)
    });
    out.textures_delta.clear();
    assert_eq!(app.ws.tab, Some(WsTab::Changes));

    // 3. Voltar ao seletor ("＋") zera `ws.tab` mantendo a barra aberta; tecla F abre Arquivos.
    app.open_surface_picker();
    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.tab, None);
    let mut out = ctx.run_ui(input(0.3, vec![key(Key::F, egui::Modifiers::NONE)]), |ui| {
        app.frame(ui)
    });
    out.textures_delta.clear();
    assert_eq!(app.ws.tab, Some(WsTab::Files));
}

#[test]
fn sidebar_zero_alloc_sort_and_search_helpers_match_lowercase() {
    let pairs = [
        ("ArtexV2", "artexv2"),
        ("Slim Desktop", "orb"),
        ("Árvore", "árvore"),
        ("Beta", "alpha"),
        ("", "a"),
    ];
    for (a, b) in pairs {
        assert_eq!(
            sidebar::cmp_case_insensitive(a, b),
            a.to_lowercase().cmp(&b.to_lowercase()),
            "cmp mismatch for ({a:?}, {b:?})"
        );
    }
    assert!(sidebar::contains_case_insensitive("Slim Desktop", "slim"));
    assert!(sidebar::contains_case_insensitive("Recon Wellhub", "well"));
    assert!(!sidebar::contains_case_insensitive("Orb", "neon"));
    assert!(sidebar::contains_case_insensitive("Projeto Ágil", "ágil"));
    assert_eq!(
        theme::tag_hue("  Slim Desktop "),
        theme::tag_hue("slim desktop")
    );
    assert_eq!(theme::tag_hue("Árvore"), theme::tag_hue("árvore"));
}

#[test]
fn sidebar_hierarchy_renders_open_projects_and_collapses_to_rail() {
    let mut st = Store::default();
    let p1 = st.add_project(
        "ArtexV2",
        PathBuf::from("/tmp/artex"),
        AgentKind::default(),
        Autonomy::default(),
    );
    let p2 = st.add_project(
        "Slim Desktop",
        PathBuf::from("/tmp/slim"),
        AgentKind::default(),
        Autonomy::default(),
    );
    let s1 = st.add_session(p1);
    let _s2 = st.add_session(p2);
    st.selected_session = Some(s1);
    let mut app = App::new(st, None, None);
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(input(0.05, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert!(app.drawn.sidebar);
    assert!(app.drawn.project_rows >= 2);
    assert!(app.drawn.session_rows >= 1);

    app.store.settings.sidebar_collapsed = true;
    app.store.settings.reduce_motion = true;
    let mut out2 = ctx.run_ui(input(0.10, vec![]), |ui| app.frame(ui));
    out2.textures_delta.clear();
    assert!(!app.drawn.sidebar);
    assert_eq!(app.sidebar_open_t, 0.0);
}

#[test]
fn composer_rgb_halo_and_effort_gradient_stay_bounded_and_distinct() {
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(420.0, 64.0));
    let (idle_b, idle_r) = composer_rgb_shapes(rect, 18.0, 0.0, 0.0, &theme::DARK);
    assert!(matches!(idle_b, egui::Shape::Noop));
    assert!(matches!(idle_r, egui::Shape::Noop));

    let (active_b, active_r) = composer_rgb_shapes(rect, 18.0, 0.25, 1.0, &theme::DARK);
    assert!(matches!(active_b, egui::Shape::Mesh(_)));
    assert!(matches!(active_r, egui::Shape::Mesh(_)));

    let low = effort_gradient_pair(0.25, true);
    let mid = effort_gradient_pair(0.50, true);
    let high = effort_gradient_pair(0.75, true);
    let max = effort_gradient_pair(1.0, true);
    assert_ne!(low, mid);
    assert_ne!(mid, high);
    assert_ne!(high, max);
    assert_eq!(spectral_color(0.0, true), spectral_color(1.0, true));
}

#[test]
fn lote5_non_turn_command_bubbles_fork_context_spend_and_duplicate_compact_guard() {
    // U5 + NEW-8: bolhas de comando local não contam como turnos de usuário.
    assert!(is_non_turn_command_bubble("/compact"));
    assert!(is_non_turn_command_bubble("/compact preserve tests"));
    assert!(is_non_turn_command_bubble("!git status"));
    assert!(is_non_turn_command_bubble("!& cargo test"));
    assert!(is_non_turn_command_bubble("/mcp"));
    assert!(is_non_turn_command_bubble("/jobs"));
    assert!(is_non_turn_command_bubble("/prompt-audit"));
    assert!(!is_non_turn_command_bubble("Explique a arquitetura"));
    assert!(!is_non_turn_command_bubble("/prompt-audit deep"));

    // U2 + U8 + U10: clique duplo em compact, non_turn_runs não limpa role_prompt_pending,
    // e fork_session_at_turn preserva spend_msg_offset e s.context.
    let mut st = Store::default();
    let pid = st.add_project("p", PathBuf::from("/tmp"), AgentKind::Slim, Autonomy::Full);
    let sid = st.add_session(pid);
    if let Some(s) = st.session_mut(sid) {
        s.agent_session = Some("sess-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (40_000, 200_000);
        s.messages.push(Msg::User {
            text: "primeiro turno".into(),
            at_ms: 1,
            model: String::new(),
        });
        s.messages.push(Msg::Assistant { text: "ok".into() });
        s.messages.push(Msg::User {
            text: "/compact".into(),
            at_ms: 2,
            model: String::new(),
        });
        s.messages.push(Msg::User {
            text: "!ls".into(),
            at_ms: 3,
            model: String::new(),
        });
        let mut link = store::SwarmLink::new("sw1", "w1", crate::swarm::roster::Role::Worker);
        link.role_prompt_pending = true;
        s.swarm = Some(link);
    }
    let mut app = App::new(st, None, None);

    // U2: com compacting ativo, nova chamada compact() é rejeitada sem duplicar bolha.
    let msg_count_before = app.store.session(sid).unwrap().messages.len();
    app.compacting.insert(sid);
    assert!(!app.compact(sid, "/compact".into(), String::new()));
    assert_eq!(
        app.store.session(sid).unwrap().messages.len(),
        msg_count_before
    );
    app.compacting.remove(&sid);

    // U8: término de non_turn_run não limpa role_prompt_pending nem entra em ended.
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    app.non_turn_runs.insert(sid);
    tx.send(AgentEvent::Done {
        summary: String::new(),
        is_error: false,
    })
    .unwrap();
    tx.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    let (ended, _) = app.drain_runs();
    assert!(
        ended.is_empty(),
        "non-turn run must not trigger swarm turn_ended"
    );
    assert!(
        app.store
            .session(sid)
            .unwrap()
            .swarm
            .as_ref()
            .unwrap()
            .role_prompt_pending,
        "non-turn run must keep role_prompt_pending true"
    );

    // U10: fork_session_at_turn copia spend_msg_offset e s.context no fim da conversa.
    let last_idx = app.store.session(sid).unwrap().messages.len() - 1;
    app.fork_session_at_turn(sid, last_idx);
    let new_sid = app.store.selected_session.unwrap();
    assert_ne!(new_sid, sid);
    let forked = app.store.session(new_sid).unwrap();
    assert_eq!(forked.spend_msg_offset, forked.messages.len());
    assert_eq!(forked.context, (40_000, 200_000));
}

#[test]
fn lote6_anthropic_1m_soft_cap_warn_threshold_and_notice_dismiss_reset() {
    let default_policy = slim_core::context::CompactionPolicy::default();
    // NEW-6: Anthropic 1M respeita soft_compaction_window_cap() == 185_000 (~17% em janela de 1M).
    let anth_1m = effective_auto_compact_pct(
        1_000_000,
        &default_policy,
        Some(slim_tui::api::LoginProvider::Anthropic),
    );
    assert_eq!(anth_1m, 17);
    assert_eq!(context_warn_pct_for(anth_1m), 12);

    // U9: 1M não-Anthropic avisa em 75% (abaixo de auto-compact em 80%) e política customizada é respeitada.
    assert_eq!(context_warn_pct_for(80), 75);
    assert_eq!(context_warn_pct_for(92), CONTEXT_WARN_PCT);
    let custom = slim_core::context::CompactionPolicy {
        reserve_tokens: 80_000,
        ..default_policy
    };
    assert_eq!(effective_auto_compact_pct(200_000, &custom, None), 60);
    let disabled = slim_core::context::CompactionPolicy {
        enabled: false,
        ..slim_core::context::CompactionPolicy::default()
    };
    assert_eq!(effective_auto_compact_pct(200_000, &disabled, None), 0);

    // U9: após compactação reduzir uso abaixo do limiar, context_notice_dismissed volta a None.
    let mut st = Store::default();
    let pid = st.add_project("p", PathBuf::from("/tmp"), AgentKind::Mock, Autonomy::Full);
    let sid = st.add_session(pid);
    if let Some(s) = st.session_mut(sid) {
        s.context = (40_000, 200_000); // 20% < 80%
    }
    let mut app = App::new(st, None, None);
    app.ui_state_mut(sid).context_notice_dismissed = Some(88);
    let ctx = headless();
    let mut out = ctx.run_ui(input(0.0, vec![]), |ui| {
        app.context_notice(ui, sid);
    });
    out.textures_delta.clear();
    assert_eq!(
        app.ui_state(sid).and_then(|u| u.context_notice_dismissed),
        None
    );
}

#[test]
fn clear_session_run_state_clears_compacting_and_non_turn_runs() {
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Full);
    app.compacting.insert(sid);
    app.non_turn_runs.insert(sid);

    app.clear_session_run_state(sid, false);

    assert!(!app.compacting.contains(&sid));
    assert!(!app.non_turn_runs.contains(&sid));
}

#[test]
fn stopping_non_turn_run_in_swarm_does_not_halt_next_turn() {
    let (mut app, _, sid) = app_with(AgentKind::Slim, Autonomy::Full);
    app.store.session_mut(sid).unwrap().swarm = Some(store::SwarmLink::new(
        "sw-stop",
        "w1",
        crate::swarm::roster::Role::Worker,
    ));
    let (h, tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    app.non_turn_runs.insert(sid);

    app.stop(sid);
    assert!(
        !app.swarm.halted.contains(&sid),
        "stopping a non-turn run must not set swarm.halted"
    );

    // Mesmo que `swarm.halted` estivesse marcado, o fim do non_turn_run deve limpá-lo.
    app.swarm.halted.insert(sid);
    tx.send(AgentEvent::Done {
        summary: String::new(),
        is_error: false,
    })
    .unwrap();
    tx.send(AgentEvent::Exited {
        code: Some(0),
        stderr_tail: String::new(),
    })
    .unwrap();
    let (ended, _) = app.drain_runs();
    assert!(ended.is_empty());
    assert!(!app.non_turn_runs.contains(&sid));
    assert!(
        !app.swarm.halted.contains(&sid),
        "finishing a non-turn run must clear swarm.halted"
    );
}

#[test]
fn execute_rewind_turn_resets_context_and_ui_sync_flags() {
    use slim_core::session::{
        DurableRecord, DurableRepo, DurableSessionHeader, Effect, JsonlRepo, ManualExecutor,
        ManualRunSpec, ProviderResponse, drive_manual, list_turns,
    };

    struct Answer;
    impl ManualExecutor for Answer {
        type Error = &'static str;
        fn execute(&mut self, effect: &Effect) -> Result<ProviderResponse, Self::Error> {
            let Effect::ProviderRequest { id, .. } = effect;
            Ok(ProviderResponse::new(format!("answer {id:?}"), None))
        }
    }

    let dir = crate::util::TestDir::new("rewind-ctx-reset");
    let sessions_dir = dir.path().join(".slim").join("sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let sess_path = sessions_dir.join("sess-1.jsonl");
    let hdr = DurableSessionHeader::new("sess-1", "1", dir.path().to_string_lossy(), None, None);
    let mut repo = JsonlRepo::create(&sess_path, hdr).unwrap();
    let mut exec = Answer;
    for i in 0..2 {
        let prompt = format!("turno {}", i + 1);
        let first_seq = repo.next_seq().unwrap();
        let op = format!("resume-sess-1-{first_seq}");
        let mut spec = ManualRunSpec::new(
            op.clone(),
            format!("{op}-attempt"),
            format!("{op}-input"),
            format!("{op}-assistant"),
            &prompt,
            first_seq,
        );
        if let Some(parent) = repo.records().iter().rev().find_map(|r| match r {
            DurableRecord::Entry { entry, .. } => Some(entry.entry_id.clone()),
            _ => None,
        }) {
            spec = spec.with_parent_entry_id(parent);
        }
        let _ = drive_manual(&mut repo, &mut exec, spec);
    }
    let turns = list_turns(&sess_path).unwrap();
    assert_eq!(turns.len(), 2);

    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    {
        let s = st.session_mut(sid).unwrap();
        s.agent_session = Some("sess-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        s.context = (150_000, 200_000);
        for i in 0..2 {
            s.messages.push(Msg::User {
                text: format!("turno {}", i + 1),
                at_ms: i as u64 + 1,
                model: String::new(),
            });
            s.messages.push(Msg::Assistant {
                text: format!("resp {}", i + 1),
            });
        }
    }

    let mut app = App::new(st, None, None);
    app.ui_state_mut(sid).context_notice_dismissed = Some(75);
    app.ui_state_mut(sid).live_weighted_synced = 12_345;

    let mut err = String::new();
    assert!(
        app.execute_rewind_turn(sid, 2, turns[1].first_seq, false, &mut err),
        "{err}"
    );
    assert_eq!(app.store.session(sid).unwrap().context, (0, 0));
    let ui_state = app.ui_state(sid).unwrap();
    assert_eq!(ui_state.context_notice_dismissed, None);
    assert_eq!(ui_state.live_weighted_synced, 0);
}

#[test]
fn auto_compact_disabled_hides_tick_and_shows_disabled_label() {
    let dir = crate::util::TestDir::new("auto-compact-disabled-ui");
    let cfg_path = slim_cli::project_config_path(dir.path());
    if let Some(parent) = cfg_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&cfg_path, "[compaction]\nenabled = false\n").unwrap();

    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Full,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.session_mut(sid).unwrap().context = (40_000, 200_000);

    let mut app = App::new(st, None, None);
    assert_eq!(app.session_auto_compact_pct(Some(sid), pid, 200_000), 0);
    assert_eq!(auto_compact_tick_frac(0), None);
    assert!(auto_compact_tick_frac(80).is_some());

    let tip = context_chip_tooltip(40_000, 200_000, 20, 0);
    assert!(tip.contains("Compactação automática desativada"), "{tip}");
    assert!(!tip.contains("em 0%"), "{tip}");

    let ctx = headless();
    let out = run_frame(&ctx, 0.0, |ui| app.context_tab(ui));
    fn collect_texts(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_texts(s, texts);
                }
            }
            _ => {}
        }
    }
    let mut labels = Vec::new();
    for s in &out.shapes {
        collect_texts(&s.shape, &mut labels);
    }
    assert!(
        labels
            .iter()
            .any(|l| l == "Compactação automática desativada"),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|l| l.contains("Auto-compact em 0%")),
        "{labels:?}"
    );
}

#[test]
fn settings_general_subagents_toggle_preserves_selection_and_warns_when_disconnected() {
    let (mut app, _, dir) = mock_app("settings-subagents-ui");
    app.use_demo_accounts();
    app.store.settings.subagent_provider = "devin".into();
    app.store.settings.subagent_model = "claude-sonnet-4-6".into();
    app.open_settings();
    app.dlg.settings_tab = SettingsTab::General;
    app.dlg.settings_jump_section = Some(4);
    let ctx = headless();
    ctx.enable_accesskit();

    let find_switch = |out: &egui::FullOutput| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .into_iter()
            .flat_map(|u| &u.nodes)
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::CheckBox
                    && n.label() == Some("Usar provedor e modelo próprios")
            })
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
    };

    let _ = run_frame(&ctx, 0.05, |ui| app.dialogs(ui.ctx()));
    let _ = run_frame(&ctx, 0.30, |ui| app.dialogs(ui.ctx()));
    let out = run_frame(&ctx, 0.60, |ui| app.dialogs(ui.ctx()));
    let sw_pos = find_switch(&out).expect("switch de Subagentes deve existir em Geral");
    assert!(!app.store.settings.subagent_custom_enabled);

    click_at(&ctx, sw_pos, 0.65, |ui| app.dialogs(ui.ctx()));
    assert!(app.store.settings.subagent_custom_enabled);

    // Provedor salvo ('devin') não está conectado em Accounts::demo("") -> deve mostrar aviso.
    let _ = run_frame(&ctx, 0.90, |ui| app.dialogs(ui.ctx()));
    let out_on = run_frame(&ctx, 1.15, |ui| app.dialogs(ui.ctx()));
    let mut texts = Vec::new();
    fn gather_txt(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| gather_txt(s, out)),
            _ => {}
        }
    }
    for s in &out_on.shapes {
        gather_txt(&s.shape, &mut texts);
    }
    assert!(
        texts.iter().any(|t| t == "Desconectado"),
        "provedor salvo desconectado deve exibir pill Desconectado: {texts:?}"
    );

    // Desligar preserva provedor e modelo salvos.
    let sw_pos2 = find_switch(&out_on).expect("switch visível com seção aberta");
    click_at(&ctx, sw_pos2, 1.20, |ui| app.dialogs(ui.ctx()));
    assert!(!app.store.settings.subagent_custom_enabled);
    assert_eq!(app.store.settings.subagent_provider, "devin");
    assert_eq!(app.store.settings.subagent_model, "claude-sonnet-4-6");

    let _ = std::fs::remove_dir_all(dir);
}
