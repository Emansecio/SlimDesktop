use super::*;
use slim_tui::api::{SessionId, ToolBatchId, ToolCallId};

fn req(resume: Option<&str>, autonomy: Autonomy, model: &str, prompt: &str) -> RunRequest {
    RunRequest {
        kind: AgentKind::Slim,
        cwd: PathBuf::from("/proj"),
        prompt: prompt.into(),
        resume: resume.map(String::from),
        model: model.into(),
        effort: String::new(),
        autonomy,
        swarm: None,
        provider: String::new(),
        show_thinking: true,
        anthropic_fast: false,
    }
}

fn feed(events: Vec<UiEvent>) -> (State, Vec<AgentEvent>) {
    let (mut st, mut out) = (State::default(), Vec::new());
    for ev in events {
        project(ev, &mut st, &mut out);
    }
    (st, out)
}

fn tool(id: &str) -> (ToolBatchId, ToolCallId) {
    (ToolBatchId("b".into()), ToolCallId(id.into()))
}

fn no_beats(out: Vec<AgentEvent>) -> Vec<AgentEvent> {
    out.into_iter().filter(|e| *e != AgentEvent::Beat).collect()
}

#[test]
fn args_cover_mode_model_and_resume() {
    assert_eq!(
        build_args(&req(None, Autonomy::Edit, " ", "oi"), None).unwrap(),
        ["--prompt", "oi", "--thinking-display", "summarized"]
    );
    assert_eq!(
        build_args(&req(None, Autonomy::Full, "", "--plan"), None).unwrap(),
        ["--prompt", "--plan", "--thinking-display", "summarized"]
    );
    assert_eq!(
        build_args(
            &req(Some("tui-1-2-3"), Autonomy::ReadOnly, "sol", "x"),
            None
        )
        .unwrap(),
        [
            "--prompt",
            "x",
            "--read-only",
            "--model",
            "sol",
            "--thinking-display",
            "summarized",
            "--resume",
            "/proj/.slim/sessions/tui-1-2-3.jsonl"
        ]
    );
    // O modo Plan e o provedor da conversa (não o que estiver ativo quando o motor abrir).
    let mut r = req(None, Autonomy::Plan, "", "y");
    r.provider = " anthropic ".into();
    assert_eq!(
        build_args(&r, None).unwrap(),
        [
            "--prompt",
            "y",
            "--plan",
            "--thinking-display",
            "summarized",
            "--provider",
            "anthropic"
        ]
    );
    // Aberto sem mensagem (um /compact ou um "!" sem motor): sem --prompt; retomando, com um vazio.
    assert_eq!(
        build_args(&req(None, Autonomy::Full, "", ""), None).unwrap(),
        ["--thinking-display", "summarized"]
    );
    assert_eq!(
        build_args(&req(Some("s1"), Autonomy::Full, "", ""), None).unwrap(),
        [
            "--prompt",
            "",
            "--thinking-display",
            "summarized",
            "--resume",
            "/proj/.slim/sessions/s1.jsonl"
        ]
    );
    // O raciocínio escondido troca o valor, não o resto.
    let mut quiet = req(None, Autonomy::Full, "", "oi");
    quiet.show_thinking = false;
    assert_eq!(
        build_args(&quiet, None).unwrap(),
        ["--prompt", "oi", "--thinking-display", "omitted"]
    );
}

#[test]
fn each_autonomy_maps_to_a_slim_mode_and_a_swarm_member_stays_in_auto() {
    assert_eq!(
        mode_of(&req(None, Autonomy::ReadOnly, "", "")),
        OperatingMode::ReadOnly
    );
    assert_eq!(
        mode_of(&req(None, Autonomy::Plan, "", "")),
        OperatingMode::Plan
    );
    assert_eq!(
        mode_of(&req(None, Autonomy::Edit, "", "")),
        OperatingMode::Auto
    );
    assert_eq!(
        mode_of(&req(None, Autonomy::Full, "", "")),
        OperatingMode::Auto
    );
    assert_eq!(
        mode_of(&req(None, Autonomy::Code, "", "")),
        OperatingMode::Code
    );
    let mut r = req(None, Autonomy::Plan, "", "");
    r.swarm = Some(board("/a", &[]));
    assert_eq!(mode_of(&r), OperatingMode::Plan);
    // No modo Código em swarm, roda no automático (sem acesso ao shell irrestrito).
    r.autonomy = Autonomy::Code;
    assert_eq!(mode_of(&r), OperatingMode::Auto);
    assert_eq!(engine_mode(Autonomy::Code, false), OperatingMode::Code);
    assert_eq!(engine_mode(Autonomy::Code, true), OperatingMode::Auto);
    assert_eq!(engine_mode(Autonomy::Plan, true), OperatingMode::Plan);
    assert_eq!(
        engine_mode(Autonomy::ReadOnly, true),
        OperatingMode::ReadOnly
    );
}

#[test]
fn code_mode_opens_the_engine_with_the_code_flag() {
    let args = build_args(&req(None, Autonomy::Code, "", "oi"), None).unwrap();
    assert_eq!(
        args,
        [
            "--prompt",
            "oi",
            "--code",
            "--thinking-display",
            "summarized"
        ]
    );
    // O agente do swarm não recebe a regra de só leitura nem de plano no modo Código.
    let mut r = req(None, Autonomy::Code, "", "tarefa");
    r.swarm = Some(board("/a", &["--swarm-mcp", "/d", "backend"]));
    assert!(!prompt_text(&r).contains(SWARM_READ_ONLY) && !prompt_text(&r).contains(SWARM_PLAN));
    assert!(
        !build_args(&r, None)
            .unwrap()
            .contains(&"--code".to_string()),
        "swarm fica no automático"
    );
}

#[test]
fn each_call_of_a_code_program_becomes_a_step_with_output_diff_and_end() {
    let (b, prog) = tool("code-1");
    let step = ToolCallId("code-1:1".into());
    let edit = ToolCallId("code-1:2".into());
    let diff = slim_core::ToolEditDiff {
        path: "src/a.rs".into(),
        hunks: vec![slim_core::ToolEditHunk {
            start_line: 3,
            removed: vec!["a".into()],
            added: vec!["b".into()],
        }],
        truncated: false,
    };
    let (_, out) = feed(vec![
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: prog.clone(),
            name: "codemode".into(),
            arguments_summary: "const files = await slim.list({});…".into(),
        },
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: step.clone(),
            name: "read".into(),
            arguments_summary: "path=src/a.rs".into(),
        },
        UiEvent::ToolStepEnded {
            batch_id: b.clone(),
            call_id: step,
            name: "read".into(),
            success: true,
            duration_ms: 3,
            output: "fn main() {}".into(),
            diff: None,
        },
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: edit.clone(),
            name: "patch".into(),
            arguments_summary: "path=src/a.rs · +1 -1".into(),
        },
        UiEvent::ToolStepEnded {
            batch_id: b.clone(),
            call_id: edit,
            name: "patch".into(),
            success: false,
            duration_ms: 2,
            output: "match count 0".into(),
            diff: Some(diff),
        },
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: prog.clone(),
            name: "codemode".into(),
            output: "{\"ok\":true}".into(),
            content_handle: None,
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: prog,
            name: "codemode".into(),
            success: true,
            duration_ms: 9,
        },
    ]);
    let steps: Vec<_> = out
        .iter()
        .filter(|e| !matches!(e, AgentEvent::Beat))
        .cloned()
        .collect();
    assert_eq!(
        steps[0],
        AgentEvent::ToolStart {
            id: "code-1".into(),
            name: "codemode".into(),
            input: "const files = await slim.list({});…".into()
        },
        "o programa fica com a primeira instrução"
    );
    assert_eq!(
        steps[1],
        AgentEvent::ToolStart {
            id: "code-1:1".into(),
            name: "read".into(),
            input: r#"{"path":"src/a.rs"}"#.into()
        }
    );
    assert_eq!(
        steps[2],
        AgentEvent::ToolEnd {
            id: "code-1:1".into(),
            output: "fn main() {}".into(),
            is_error: false
        }
    );
    assert!(
        matches!(&steps[3], AgentEvent::ToolStart { id, name, .. } if id == "code-1:2" && name == "patch")
    );
    let AgentEvent::ToolInput { id, input } = &steps[4] else {
        panic!("{steps:?}")
    };
    assert_eq!(id, "code-1:2");
    assert!(
        input.contains("+b"),
        "o diff da edição abre no passo: {input}"
    );
    assert_eq!(
        steps[5],
        AgentEvent::ToolEnd {
            id: "code-1:2".into(),
            output: "match count 0".into(),
            is_error: true
        }
    );
    assert_eq!(
        steps[6],
        AgentEvent::ToolEnd {
            id: "code-1".into(),
            output: "{\"ok\":true}".into(),
            is_error: false
        }
    );
    assert_eq!(steps.len(), 7, "{steps:?}");
}

#[test]
fn the_engine_key_ignores_the_mode_and_the_prompt() {
    let a = req(Some("s"), Autonomy::ReadOnly, "sol", "um");
    let mut b = req(None, Autonomy::Full, " sol ", "dois");
    assert_eq!(
        EngineKey::of(&a),
        EngineKey::of(&b),
        "o modo troca no motor vivo"
    );
    b.effort = "high".into();
    assert_ne!(EngineKey::of(&a), EngineKey::of(&b));
    b.effort = "high; rm".into();
    assert_eq!(
        EngineKey::of(&a),
        EngineKey::of(&b),
        "esforço que o Slim não aceita é o padrão"
    );
    b.show_thinking = false;
    assert_ne!(
        EngineKey::of(&a),
        EngineKey::of(&b),
        "mostrar o raciocínio separa motores"
    );
    b.show_thinking = true;
    b.provider = "anthropic".into();
    assert_ne!(EngineKey::of(&a), EngineKey::of(&b));
    let mut c = req(None, Autonomy::Full, "sol", "x");
    c.swarm = Some(board("/a", &[]));
    assert_ne!(
        EngineKey::of(&a),
        EngineKey::of(&c),
        "o quadro do swarm faz parte do motor"
    );
}

#[test]
fn session_id_cannot_leave_the_sessions_folder() {
    for bad in ["", "../x", "a/b", "a.b", "a b"] {
        assert!(session_path(Path::new("/proj"), bad).is_none(), "{bad:?}");
        assert!(
            build_args(&req(Some(bad), Autonomy::Edit, "", "x"), None).is_err(),
            "{bad:?}"
        );
    }
}

fn board(command: &str, args: &[&str]) -> SwarmRun {
    SwarmRun {
        server: "slim_swarm".into(),
        command: command.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        system_prompt: "You are the coordinator.".into(),
    }
}

#[test]
fn a_swarm_member_gets_the_board_and_its_role_in_the_first_message() {
    let mut r = req(None, Autonomy::Full, "", "Board: #3 calls you.");
    r.swarm = Some(board(
        "/apps/Slim Desktop",
        &["--swarm-mcp", "/d", "backend"],
    ));
    let args = build_args(&r, Some(Path::new("/tmp/q.toml"))).unwrap();
    assert_eq!(
        args,
        [
            "--prompt",
            "You are the coordinator.\n\n---\n\nBoard: #3 calls you.",
            "--thinking-display",
            "summarized",
            "--mcp-config",
            "/tmp/q.toml"
        ]
    );
    // Na conversa retomada o papel já está lá.
    r.resume = Some("tui-1".into());
    assert_eq!(prompt_text(&r), "Board: #3 calls you.");
    // No motor nativo Slim, `ReadOnly` e `Plan` preservam o OperatingMode real com allowlist MCP
    // e sem injetar regra extra que muda o prefixo de prompt; Legacy continua usando a regra em texto.
    r.autonomy = Autonomy::ReadOnly;
    let args = build_args(&r, Some(Path::new("/tmp/q.toml"))).unwrap();
    assert!(args.contains(&"--read-only".to_string()), "{args:?}");
    assert_eq!(mode_of(&r), OperatingMode::ReadOnly);
    assert_eq!(args[1], "Board: #3 calls you.");
    r.kind = AgentKind::Legacy;
    assert_eq!(
        prompt_text(&r),
        format!("{SWARM_READ_ONLY}\n\nBoard: #3 calls you.")
    );
    r.kind = AgentKind::Slim;
    r.resume = None;
    assert!(prompt_text(&r).starts_with("You are the coordinator.\n\n---\n\nBoard: #3"));
    r.resume = Some("tui-1".into());
    r.autonomy = Autonomy::Plan;
    assert_eq!(mode_of(&r), OperatingMode::Plan);
    assert_eq!(prompt_text(&r), "Board: #3 calls you.");
    r.kind = AgentKind::Legacy;
    assert_eq!(
        prompt_text(&r),
        format!("{SWARM_PLAN}\n\nBoard: #3 calls you.")
    );
    r.kind = AgentKind::Slim;
    r.autonomy = Autonomy::Edit;
    assert_eq!(prompt_text(&r), "Board: #3 calls you.");
    assert_eq!(engine_mode(Autonomy::Plan, false), OperatingMode::Plan);
    assert_eq!(
        engine_mode(Autonomy::ReadOnly, false),
        OperatingMode::ReadOnly
    );
    // Fora do swarm nada muda no texto.
    assert_eq!(prompt_text(&req(None, Autonomy::ReadOnly, "", "oi")), "oi");
}

#[test]
fn context_telemetry_computes_weighted_tokens_and_promotes_keep_alive_on_ttl_drift() {
    let t = ContextTelemetry {
        uncached_input_tokens: 1_000,
        cache_write_tokens: 4_000,
        cache_read_tokens: 100_000,
        output_tokens: 500,
        ..ContextTelemetry::default()
    };
    assert_eq!(t.weighted_tokens(), 1_000 + 5_000 + 10_000 + 2_000);
    assert_eq!(t.cache_hit_pct(), Some(95));

    let dir = std::env::temp_dir().join(format!("slim-drift-promo-{}", std::process::id()));
    update_live_context(
        &dir,
        Some("sess-drift"),
        vec![ContextUpdate::Drift(CacheDriftInfo {
            hit_ratio_pct: 12,
            input_tokens: 40_000,
            cache_read_tokens: 4_800,
            cause: "provider_eviction_or_ttl_expired".into(),
        })],
    );
    let snap = context_telemetry_snapshot(&dir, "sess-drift").unwrap();
    assert_eq!(snap.drift_count, 1);
    assert!(lock(&KEEP_ALIVE_PROMOTED).contains(&(dir.clone(), "sess-drift".to_string())));
    lock(&LIVE_CONTEXT).remove(&(dir.clone(), "sess-drift".to_string()));
    lock(&KEEP_ALIVE_PROMOTED).remove(&(dir, "sess-drift".to_string()));
}

#[test]
fn the_board_config_is_toml_with_every_value_quoted_and_goes_away_with_the_engine() {
    let sw = board("/apps/a \"b\"\\c", &["--swarm-mcp", "/d/x y", "back\nend"]);
    assert_eq!(
        mcp_toml(&sw),
        "[mcp.servers.\"slim_swarm\"]\ncommand = \"/apps/a \\\"b\\\"\\\\c\"\nargs = [\"--swarm-mcp\", \"/d/x y\", \"back\\nend\"]\nexposure = \"direct\"\ndescription = \"The shared board of this Slim Desktop swarm\"\n"
    );
    let (a, b) = (McpFile::write(&sw).unwrap(), McpFile::write(&sw).unwrap());
    assert_ne!(a.0, b.0, "cada motor tem o seu arquivo");
    assert_eq!(std::fs::read_to_string(&a.0).unwrap(), mcp_toml(&sw));
    let path = a.0.clone();
    drop(a);
    assert!(!path.exists() && b.0.exists());
}

#[test]
fn the_tokens_of_each_request_add_up_in_the_done_line() {
    let (st, out) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::UsagePartial {
            input_tokens: 12_000,
            output_tokens: 0,
        },
        UiEvent::Usage {
            input_tokens: 345,
            output_tokens: 678,
        },
        UiEvent::Usage {
            input_tokens: 1_000,
            output_tokens: 1_000,
        },
        UiEvent::RunCompleted { run_id: 1 },
    ]);
    assert_eq!(st.usage.tokens, (13_345, 1_678));
    assert_eq!(
        out.last(),
        Some(&AgentEvent::Done {
            summary: "13.345 tokens de entrada, 1.678 de saída".into(),
            is_error: false
        })
    );
    let (_, out) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::RunCompleted { run_id: 1 },
    ]);
    assert_eq!(
        out.last(),
        Some(&AgentEvent::Done {
            summary: String::new(),
            is_error: false
        }),
        "sem uso informado, sem número"
    );
}

#[test]
fn a_run_becomes_session_text_tools_and_done() {
    let (b, c) = tool("t1");
    let (st, out) = feed(vec![
        UiEvent::SessionSnapshot {
            session_id: SessionId("tui-9".into()),
            cwd: "/proj".into(),
            skill_names: vec![],
        },
        UiEvent::run_started(1),
        UiEvent::ThinkingDelta { text: "hm".into() },
        UiEvent::AssistantDelta {
            text: "Vou ".into(),
        },
        UiEvent::AssistantDelta {
            text: "ler.".into(),
        },
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "read".into(),
            arguments_summary: "a.txt".into(),
        },
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "read".into(),
            output: "x".repeat(MAX_TOOL_OUTPUT + 10),
            content_handle: None,
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: c,
            name: "read".into(),
            success: false,
            duration_ms: 3,
        },
        UiEvent::RunCompleted { run_id: 1 },
    ]);
    assert_eq!(st.end, Some(End::Completed));
    assert_eq!(
        st.session.as_deref(),
        Some("tui-9"),
        "o motor se registra com a sessão"
    );
    assert!(st.tools.outputs.is_empty());
    let out = no_beats(out);
    assert_eq!(out[0], AgentEvent::SessionId("tui-9".into()));
    assert_eq!(out[1], AgentEvent::ThinkingDelta("hm".into()));
    assert_eq!(
        out[2..4],
        [
            AgentEvent::TextDelta("Vou ".into()),
            AgentEvent::TextDelta("ler.".into())
        ]
    );
    assert_eq!(
        out[4],
        AgentEvent::ToolStart {
            id: "t1".into(),
            name: "read".into(),
            input: "a.txt".into()
        }
    );
    match &out[5] {
        AgentEvent::ToolEnd {
            id,
            output,
            is_error,
        } => {
            assert!(id == "t1" && *is_error);
            assert!(output.contains("caracteres omitidos") && output.len() < MAX_TOOL_OUTPUT + 60);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        out[6],
        AgentEvent::Done {
            summary: String::new(),
            is_error: false
        }
    );
}

fn page(n: u64, text: &str, next: Option<u64>) -> UiEvent {
    UiEvent::ContentPageLoaded {
        handle: ContentHandle("h".into()),
        request_id: ContentRequestId(n),
        cursor: None,
        text: text.into(),
        next_cursor: next.map(PageCursor),
    }
}

#[test]
fn the_whole_tool_output_comes_in_pages_before_the_step_ends() {
    let (b, c) = tool("t1");
    let (mut st, mut out) = (State::default(), Vec::new());
    for ev in [
        UiEvent::run_started(1),
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            arguments_summary: "command=cargo test · limit 600s".into(),
        },
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            output: "exit 101".into(),
            content_handle: Some(ContentHandle("h".into())),
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: c,
            name: "shell".into(),
            success: false,
            duration_ms: 3,
        },
        UiEvent::RunCompleted { run_id: 1 },
    ] {
        project(ev, &mut st, &mut out);
    }
    // Pediu head/tail direto em uma chamada só; o fim da ferramenta e o da execução esperam por ela.
    assert!(
        matches!(
            st.cmds.as_slice(),
            [UiCommand::RequestContentHeadTail {
                request_id: ContentRequestId(1),
                max_bytes: MAX_TOOL_OUTPUT,
                ..
            }]
        ),
        "{:?}",
        st.cmds
    );
    assert!(st.end.is_none() && st.tools.deferred.is_some());
    assert!(
        !out.iter()
            .any(|e| matches!(e, AgentEvent::ToolEnd { .. } | AgentEvent::Done { .. }))
    );
    assert_eq!(
        out.iter()
            .find(|e| matches!(e, AgentEvent::ToolStart { .. })),
        Some(&AgentEvent::ToolStart {
            id: "t1".into(),
            name: "shell".into(),
            input: r#"{"command":"cargo test"}"#.into()
        })
    );
    st.cmds.clear();
    // Página do meio: pede a próxima, com o cursor que o Slim deu.
    project(page(1, "exit 101\nstdout:\n", Some(18)), &mut st, &mut out);
    assert!(matches!(
        st.cmds.as_slice(),
        [UiCommand::RequestContentPage {
            request_id: ContentRequestId(2),
            cursor: Some(PageCursor(18)),
            ..
        }]
    ));
    // Página que não é desta conversa: ignorada.
    project(page(99, "lixo", None), &mut st, &mut out);
    project(
        page(2, "error[E0308]: mismatched types", None),
        &mut st,
        &mut out,
    );
    let out = no_beats(out);
    let tail = &out[out.len() - 2..];
    assert_eq!(
        tail[0],
        AgentEvent::ToolEnd {
            id: "t1".into(),
            output: "exit 101\nstdout:\nerror[E0308]: mismatched types".into(),
            is_error: true
        }
    );
    assert!(matches!(tail[1], AgentEvent::Done { .. }));
    assert_eq!(st.end, Some(End::Completed));
}

/// Saída bem maior que o que se mostra: as páginas são lidas até a última, e o que fica é o
/// começo e o fim de verdade (não o fim das primeiras páginas), com a conta certa do que saiu.
#[test]
fn a_long_tool_output_keeps_its_real_end() {
    let (b, c) = tool("t1");
    let (mut st, mut out) = (State::default(), Vec::new());
    for ev in [
        UiEvent::run_started(1),
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            arguments_summary: "command=cargo test · limit 600s".into(),
        },
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            output: "exit 101".into(),
            content_handle: Some(ContentHandle("h".into())),
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: c,
            name: "shell".into(),
            success: false,
            duration_ms: 3,
        },
    ] {
        project(ev, &mut st, &mut out);
    }
    // 40 páginas de 16 KiB (640 KiB): dez vezes o teto antigo de leitura.
    let (pages, size) = (40u64, 16 * 1024);
    for n in 1..=pages {
        let last = n == pages;
        let mut text = format!("página {n:02} ").repeat(size / 11);
        if n == 1 {
            text.insert_str(0, "COMEÇO ");
        }
        if last {
            text.push_str("error[E0308]: o erro está no fim");
        }
        st.cmds.clear();
        project(
            page(n, &text, (!last).then_some(n * size as u64)),
            &mut st,
            &mut out,
        );
        assert_eq!(
            st.cmds.len(),
            usize::from(!last),
            "página {n}: pede a seguinte até a última"
        );
    }
    let out = no_beats(out);
    match out.last() {
        Some(AgentEvent::ToolEnd {
            id,
            output,
            is_error,
        }) => {
            assert!(id == "t1" && *is_error);
            assert!(output.starts_with("COMEÇO página 01"), "{}", &output[..40]);
            assert!(
                output.ends_with("error[E0308]: o erro está no fim"),
                "o fim é o da saída inteira"
            );
            assert!(
                output.contains("página 40") && !output.contains("página 04"),
                "o meio sai, não o fim"
            );
            assert!(output.contains("caracteres omitidos") && output.len() < MAX_TOOL_OUTPUT + 60);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_failed_page_keeps_the_preview_and_a_late_page_does_not_hold_the_end() {
    let (b, c) = tool("t1");
    let start = |st: &mut State, out: &mut Vec<AgentEvent>| {
        for ev in [
            UiEvent::ToolStarted {
                batch_id: b.clone(),
                call_id: c.clone(),
                name: "read".into(),
                arguments_summary: "path=a.rs".into(),
            },
            UiEvent::ToolOutput {
                batch_id: b.clone(),
                call_id: c.clone(),
                name: "read".into(),
                output: "primeira linha".into(),
                content_handle: Some(ContentHandle("h".into())),
            },
            UiEvent::ToolEnded {
                batch_id: b.clone(),
                call_id: c.clone(),
                name: "read".into(),
                success: true,
                duration_ms: 3,
            },
        ] {
            project(ev, st, out);
        }
    };
    let (mut st, mut out) = (State::default(), Vec::new());
    start(&mut st, &mut out);
    project(
        UiEvent::ContentPageFailed {
            handle: ContentHandle("h".into()),
            request_id: ContentRequestId(1),
            cursor: None,
            message: "no longer retained".into(),
        },
        &mut st,
        &mut out,
    );
    assert!(out.contains(&AgentEvent::ToolEnd {
        id: "t1".into(),
        output: "primeira linha".into(),
        is_error: false
    }));
    // Sem resposta a tempo: o fim sai com a prévia e a execução acaba.
    let (mut st, mut out) = (State::default(), Vec::new());
    start(&mut st, &mut out);
    project(UiEvent::RunCompleted { run_id: 1 }, &mut st, &mut out);
    assert!(st.end.is_none());
    flush_pages(&mut st, &mut out);
    assert!(out.contains(&AgentEvent::ToolEnd {
        id: "t1".into(),
        output: "primeira linha".into(),
        is_error: false
    }));
    assert_eq!(st.end, Some(End::Completed));
    project(page(1, "tarde demais", None), &mut st, &mut out);
    assert_eq!(
        out.iter()
            .filter(|e| matches!(e, AgentEvent::ToolEnd { .. }))
            .count(),
        1
    );
}

#[test]
fn a_long_output_keeps_its_beginning_and_its_end() {
    let mut p = Page::default();
    p.push(&"a".repeat(15_000));
    p.push(&"b".repeat(30_000));
    p.push("ERRO NO FIM");
    let text = p.text();
    assert!(
        text.starts_with(&"a".repeat(MAX_TOOL_OUTPUT / 2)) && text.ends_with("ERRO NO FIM"),
        "{}",
        &text[..40]
    );
    assert!(
        text.contains("(25011 caracteres omitidos)"),
        "{}",
        &text[9_990..10_060]
    );
    assert!(text.len() < MAX_TOOL_OUTPUT + 60);
    // Curto: vem inteiro, sem marca.
    let mut p = Page::default();
    p.push("ok\n");
    p.push("fim");
    assert_eq!(p.text(), "ok\nfim");
    // Corte em letra de mais de um byte não quebra o texto.
    assert!(
        clip_ends(&"é".repeat(MAX_TOOL_OUTPUT), MAX_TOOL_OUTPUT).contains("caracteres omitidos")
    );
}

#[test]
fn the_tool_summary_becomes_the_input_the_conversation_reads() {
    let (input, stats) = tool_input("patch", "path=src/a.rs · +3 -1");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&input).unwrap(),
        serde_json::json!({"path": "src/a.rs", "added": 3, "removed": 1})
    );
    assert_eq!(stats, Some((3, 1)));
    assert_eq!(
        tool_input("shell", "command=ls -la · limit 600s").0,
        r#"{"command":"ls -la"}"#
    );
    assert_eq!(
        tool_input("shell", "program=cargo \"test\" · limit 1s").0,
        r#"{"command":"cargo \"test\""}"#
    );
    assert_eq!(tool_input("read", "path=a=b.rs").0, r#"{"path":"a=b.rs"}"#);
    assert_eq!(
        tool_input("search", "query=fn main").0,
        r#"{"query":"fn main"}"#
    );
    assert_eq!(tool_input("list", "glob=*.rs").0, r#"{"pattern":"*.rs"}"#);
    // Fora do shell, " · limit" é parte do valor; o que não se reconhece fica como veio.
    assert_eq!(
        tool_input("read", "path=x · limit 3").0,
        r#"{"path":"x · limit 3"}"#
    );
    assert_eq!(
        tool_input("mcp", "slim_swarm.board_post"),
        ("slim_swarm.board_post".to_string(), None)
    );
    assert_eq!(tool_input("x", "name=abc").0, "name=abc");
    assert_eq!(tool_input("x", "").0, "");
    assert_eq!(
        tool_input("patch", "path=a · +x -1").0,
        r#"{"path":"a · +x -1"}"#,
        "números que não são números"
    );
}

#[test]
fn a_patch_diff_updates_the_step_input() {
    let (b, c) = tool("p1");
    let diff = slim_core::ToolEditDiff {
        path: "src/a.rs".into(),
        hunks: vec![slim_core::ToolEditHunk {
            start_line: 12,
            removed: vec!["old".into()],
            added: vec!["new".into(), "more".into()],
        }],
        truncated: false,
    };
    let (_, out) = feed(vec![
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "patch".into(),
            arguments_summary: "path=src/a.rs · +5 -1".into(),
        },
        UiEvent::ToolDiff {
            batch_id: b,
            call_id: c,
            diff: diff.clone(),
        },
    ]);
    let AgentEvent::ToolInput { id, input } = &out[1] else {
        panic!("{out:?}")
    };
    let v: serde_json::Value = serde_json::from_str(input).unwrap();
    assert_eq!(id, "p1");
    assert_eq!(
        (
            v["path"].as_str(),
            v["added"].as_u64(),
            v["removed"].as_u64()
        ),
        (Some("src/a.rs"), Some(5), Some(1)),
        "as contas do resumo valem mesmo com o diff cortado"
    );
    assert_eq!(v["patch"], "@@ -12,1 +12,2 @@\n-old\n+new\n+more\n");
    // Sem resumo: as contas vêm do próprio diff.
    let v: serde_json::Value = serde_json::from_str(&diff_input(&diff, None)).unwrap();
    assert_eq!(
        (v["added"].as_u64(), v["removed"].as_u64()),
        (Some(2), Some(1))
    );
    // Diff cortado pelo Slim: o cartão diz que faltam linhas, e o aviso não conta como linha.
    let cut = slim_core::ToolEditDiff {
        truncated: true,
        ..diff
    };
    let v: serde_json::Value = serde_json::from_str(&diff_input(&cut, None)).unwrap();
    assert_eq!(
        v["patch"],
        "@@ -12,1 +12,2 @@\n-old\n+new\n+more\n@@ diff cortado: linhas omitidas @@\n"
    );
    assert_eq!(
        (v["added"].as_u64(), v["removed"].as_u64()),
        (Some(2), Some(1))
    );
}

fn todos(items: &[(&str, slim_tui::api::TodoItemStatus)]) -> UiEvent {
    UiEvent::TodoChanged {
        items: items
            .iter()
            .enumerate()
            .map(|(i, (t, s))| slim_tui::api::TodoItemView {
                reason: None,
                id: Some(i as u64 + 1),
                title: (*t).into(),
                status: *s,
            })
            .collect(),
    }
}

#[test]
fn the_slim_todo_list_becomes_one_todo_write_step() {
    use slim_tui::api::TodoItemStatus::*;
    let (b, c) = tool("t1");
    let list = todos(&[
        ("ler", Completed),
        ("editar", InProgress),
        ("testar", Blocked),
        ("x", Cancelled),
    ]);
    let (st, out) = feed(vec![
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "todo".into(),
            arguments_summary: "editar".into(),
        },
        list.clone(),
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "todo".into(),
            output: "todo 2 [in_progress]: editar".into(),
            content_handle: None,
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: c,
            name: "todo".into(),
            success: true,
            duration_ms: 1,
        },
        list.clone(),
        todos(&[]),
    ]);
    assert!(st.tools.todo_calls.is_empty() && st.tools.outputs.is_empty());
    let json = r#"{"todos":[{"content":"ler","status":"completed"},{"content":"editar","status":"in_progress"},{"content":"testar","status":"pending"},{"content":"x","status":"cancelled"}]}"#;
    assert_eq!(
        no_beats(out),
        [
            AgentEvent::ToolStart {
                id: "slim-todo-1".into(),
                name: "todo_write".into(),
                input: json.into()
            },
            AgentEvent::ToolEnd {
                id: "slim-todo-1".into(),
                output: String::new(),
                is_error: false
            },
        ],
        "a `todo` nativa some; a repetição e a lista vazia não geram passo"
    );
    // Uma lista nova vira outro passo, com id próprio.
    let (mut st, mut out) = (st, Vec::new());
    project(
        todos(&[("ler", Completed), ("editar", Completed)]),
        &mut st,
        &mut out,
    );
    assert!(
        matches!(&out[0], AgentEvent::ToolStart { id, name, .. } if id == "slim-todo-2" && name == "todo_write")
    );
    // A mensagem seguinte no mesmo motor lembra da lista: a mesma não volta como passo novo.
    let host_memory = Memory {
        last_todos: st.tools.last_todos.clone(),
        todo_steps: st.tools.todo_steps,
        ..Memory::default()
    };
    let mut next = State {
        tools: ToolsState {
            last_todos: host_memory.last_todos,
            todo_steps: host_memory.todo_steps,
            ..ToolsState::default()
        },
        ..State::default()
    };
    let mut out = Vec::new();
    project(
        todos(&[("ler", Completed), ("editar", Completed)]),
        &mut next,
        &mut out,
    );
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn a_failed_slim_todo_call_stays_visible() {
    let (b, c) = tool("t2");
    let (st, out) = feed(vec![
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "todo".into(),
            arguments_summary: "x".into(),
        },
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "todo".into(),
            output: "invalid todo arguments".into(),
            content_handle: None,
        },
        UiEvent::ToolEnded {
            batch_id: b,
            call_id: c,
            name: "todo".into(),
            success: false,
            duration_ms: 1,
        },
    ]);
    assert!(st.tools.todo_calls.is_empty() && st.tools.outputs.is_empty());
    assert_eq!(
        no_beats(out),
        [
            AgentEvent::ToolStart {
                id: "t2".into(),
                name: "todo".into(),
                input: "x".into()
            },
            AgentEvent::ToolEnd {
                id: "t2".into(),
                output: "invalid todo arguments".into(),
                is_error: true
            },
        ]
    );
}

#[test]
fn failures_stops_and_cancel_end_the_run() {
    let (st, out) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::RunFailed {
            run_id: Some(1),
            message: "401".into(),
        },
    ]);
    assert_eq!(st.end, Some(End::Failed));
    assert!(out.contains(&AgentEvent::Error("401".into())));
    let (st, out) = feed(vec![UiEvent::RunStopped {
        run_id: 1,
        message: "limite de turnos".into(),
    }]);
    assert_eq!(st.end, Some(End::Failed));
    assert!(matches!(&out[0], AgentEvent::Error(m) if m.contains("limite de turnos")));
    let (st, out) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::RunCancelled { run_id: 1 },
    ]);
    assert_eq!(st.end, Some(End::Cancelled));
    assert_eq!(out, [AgentEvent::Beat]);
    let (st, _) = feed(vec![UiEvent::FatalError {
        run_id: None,
        message: "x".into(),
    }]);
    assert!(
        st.dead && st.end == Some(End::Failed),
        "erro fatal fecha o motor"
    );
}

#[test]
fn a_refused_prompt_fails_with_the_reason_that_follows() {
    let (st, out) = feed(vec![
        UiEvent::Notification {
            message: "aviso comum".into(),
        },
        UiEvent::RestoreDraft { text: "oi".into() },
        UiEvent::Notification {
            message: "Use /revisar TAREFA".into(),
        },
    ]);
    assert_eq!(st.end, Some(End::Failed));
    assert_eq!(
        out,
        [
            AgentEvent::Raw("aviso comum".into()),
            AgentEvent::Error("Use /revisar TAREFA".into())
        ]
    );
    // Sem login do provedor: o motivo em português, e o motor não serve mais para mensagens.
    let (st, out) = feed(vec![
        UiEvent::RestoreDraft { text: "oi".into() },
        UiEvent::Notification {
            message: NO_PROVIDER.into(),
        },
    ]);
    assert!(st.end == Some(End::Failed) && st.no_provider);
    assert_eq!(out, [AgentEvent::Error(NO_PROVIDER_PT.into())]);
    let (st, out) = feed_into(
        State {
            admission: Some(admission(3)),
            ..State::default()
        },
        vec![UiEvent::PromptPreparationFailed {
            admission: admission(3),
            message: NO_PROVIDER.into(),
        }],
    );
    assert!(
        st.end == Some(End::Failed)
            && st.no_provider
            && out == [AgentEvent::Error(NO_PROVIDER_PT.into())]
    );
    let (st, out) = feed_into(
        State {
            compact: true,
            ..State::default()
        },
        vec![UiEvent::Notification {
            message: NO_PROVIDER.into(),
        }],
    );
    assert!(
        st.end == Some(End::Failed)
            && st.no_provider
            && out == [AgentEvent::Error(NO_PROVIDER_PT.into())],
        "o /compact também"
    );
    // Com a execução em curso, devolver o rascunho não é recusa.
    let (st, _) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::RestoreDraft { text: "x".into() },
    ]);
    assert!(st.refused.is_none() && st.end.is_none());
}

#[test]
fn a_compact_that_does_not_run_ends_with_the_reason() {
    let mut st = State {
        compact: true,
        ..State::default()
    };
    let mut out = Vec::new();
    project(
        UiEvent::Notification {
            message: "Already compacted".into(),
        },
        &mut st,
        &mut out,
    );
    assert_eq!(
        out,
        [
            AgentEvent::Raw("Already compacted".into()),
            AgentEvent::Done {
                summary: String::new(),
                is_error: false
            }
        ]
    );
    assert_eq!(st.end, Some(End::Completed));
    // Rodando, o aviso é só um aviso.
    let mut st = State {
        compact: true,
        ..State::default()
    };
    let mut out = Vec::new();
    project(UiEvent::run_started(2), &mut st, &mut out);
    project(
        UiEvent::Notification {
            message: "x".into(),
        },
        &mut st,
        &mut out,
    );
    assert!(st.end.is_none() && out.contains(&AgentEvent::Raw("x".into())));
}

#[test]
fn questions_and_approvals_wait_for_the_person() {
    let id = |s: &str| InteractionRequestId(s.into());
    let opt = |l: &str, d: &str| slim_core::QuestionOption {
        label: l.into(),
        description: d.into(),
    };
    let (mut st, out) = feed(vec![
        UiEvent::QuestionRequired {
            request_id: id("q1"),
            question: "Qual pasta?".into(),
            options: vec![opt("src", "o código"), opt("docs", "")],
            persisted: false,
        },
        UiEvent::ApprovalRequired {
            request_id: id("a1"),
            summary: "rm -rf build".into(),
            persisted: false,
        },
        UiEvent::InputRequired {
            request_id: id("i1"),
            prompt: "Nome da branch?".into(),
            options: vec!["main".into()],
            persisted: false,
        },
    ]);
    assert!(st.end.is_none());
    assert_eq!(
        out[0],
        AgentEvent::Ask {
            id: "q1".into(),
            kind: AskKind::Question,
            text: "Qual pasta?".into(),
            options: vec!["src\no código".into(), "docs".into()]
        }
    );
    assert!(
        matches!(&out[1], AgentEvent::Ask { kind: AskKind::Approval, text, .. } if text == "rm -rf build")
    );
    // Opção escolhida vai com o rótulo (sem a descrição); aprovação; texto livre.
    let q = answer(&mut st, "q1", Reply::Choice(0, String::new())).unwrap();
    assert!(
        matches!(&q, UiCommand::AnswerQuestion { request_id, answer } if *request_id == id("q1") && answer.answer == "src" && answer.source == slim_core::QuestionAnswerSource::Option { option_index: 0 })
    );
    assert_eq!(
        answer(&mut st, "a1", Reply::Approve),
        Some(UiCommand::Approve {
            request_id: id("a1")
        })
    );
    assert_eq!(
        answer(&mut st, "a1", Reply::Approve),
        None,
        "cada pedido é respondido uma vez"
    );
    assert_eq!(
        answer(&mut st, "i1", Reply::Text("feat/x".into())),
        Some(UiCommand::AnswerInput {
            request_id: id("i1"),
            answer: "feat/x".into()
        })
    );
    // Permissão que não cabe no pedido recusa.
    let (mut st, _) = feed(vec![UiEvent::ApprovalRequired {
        request_id: id("a2"),
        summary: "x".into(),
        persisted: false,
    }]);
    assert_eq!(
        answer(&mut st, "a2", Reply::Text("sim".into())),
        Some(UiCommand::Reject {
            request_id: id("a2")
        })
    );
}

fn custom_answer(cmd: Option<UiCommand>) -> String {
    match cmd {
        Some(UiCommand::AnswerQuestion { answer, .. }) => {
            assert_eq!(answer.source, slim_core::QuestionAnswerSource::Custom);
            answer.answer
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_question_is_never_rejected() {
    let id = |s: &str| InteractionRequestId(s.into());
    let question = |n: &str| UiEvent::QuestionRequired {
        request_id: id(n),
        question: "?".into(),
        options: vec![],
        persisted: false,
    };
    let (mut st, _) = feed(vec![
        question("q1"),
        question("q2"),
        question("q3"),
        question("q4"),
        question("q5"),
    ]);
    // Escolha fora da lista vira resposta livre com o texto dela.
    assert_eq!(
        custom_answer(answer(&mut st, "q1", Reply::Choice(3, "x".into()))),
        "x"
    );
    // Recusar, ou nada escrito: "não quis responder" (o agente segue em vez de travar).
    assert_eq!(
        custom_answer(answer(&mut st, "q2", Reply::Reject)),
        DECLINED
    );
    assert_eq!(
        custom_answer(answer(&mut st, "q3", Reply::Text("  ".into()))),
        DECLINED
    );
    // Longa demais: cortada no limite do Slim, numa fronteira de caractere.
    let long = "ç".repeat(slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES);
    let cut = custom_answer(answer(&mut st, "q4", Reply::Text(long)));
    assert!(
        cut.len() <= slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES
            && cut.len() > slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES - 2
            && cut.chars().all(|c| c == 'ç')
    );
    assert_eq!(
        custom_answer(answer(&mut st, "q5", Reply::Text("pode".into()))),
        "pode"
    );
}

#[test]
fn a_refused_answer_reopens_the_question_with_the_reason() {
    let id = |s: &str| InteractionRequestId(s.into());
    let (mut st, _) = feed(vec![UiEvent::QuestionRequired {
        request_id: id("q1"),
        question: "Qual?".into(),
        options: vec![],
        persisted: false,
    }]);
    answer(&mut st, "q1", Reply::Text("a".into())).unwrap();
    let mut out = Vec::new();
    project(
        UiEvent::InteractionAcknowledged {
            request_id: id("q1"),
            accepted: false,
            message: "question does not belong to the active run".into(),
        },
        &mut st,
        &mut out,
    );
    assert_eq!(
        out[0],
        AgentEvent::Raw(
            "O Slim não aceitou a resposta: question does not belong to the active run".into()
        )
    );
    assert_eq!(
        out[1],
        AgentEvent::Ask {
            id: "q1".into(),
            kind: AskKind::Question,
            text: "Qual?".into(),
            options: vec![]
        }
    );
    assert!(
        answer(&mut st, "q1", Reply::Text("b".into())).is_some(),
        "dá para responder de novo"
    );
    // Confirmada: não reabre mais nada.
    let mut out = Vec::new();
    project(
        UiEvent::InteractionAcknowledged {
            request_id: id("q1"),
            accepted: true,
            message: String::new(),
        },
        &mut st,
        &mut out,
    );
    assert!(out.is_empty() && st.answered.is_empty());
    // Permissão recusada pelo Slim: só o motivo (não há como responder de outro jeito).
    let (mut st, _) = feed(vec![UiEvent::ApprovalRequired {
        request_id: id("a1"),
        summary: "x".into(),
        persisted: false,
    }]);
    answer(&mut st, "a1", Reply::Approve).unwrap();
    let mut out = Vec::new();
    project(
        UiEvent::InteractionAcknowledged {
            request_id: id("a1"),
            accepted: false,
            message: "route unavailable".into(),
        },
        &mut st,
        &mut out,
    );
    assert_eq!(out.len(), 1);
    assert!(st.asks.is_empty());
}

#[test]
fn messages_in_transit_wait_for_the_run_and_come_back_when_not_delivered() {
    let mut st = State {
        echo: true,
        ..State::default()
    };
    let mut out = Vec::new();
    // Antes de a execução começar: guardada.
    steer(&mut st, "antes".into());
    assert!(st.cmds.is_empty());
    project(UiEvent::run_started(1), &mut st, &mut out);
    assert_eq!(st.cmds, [UiCommand::Steer("antes".into())]);
    steer(&mut st, "durante".into());
    steer(&mut st, "terceira".into());
    // O Slim repete a mensagem da execução; depois confirma as em trânsito, na ordem.
    project(
        UiEvent::UserMessageAdded {
            text: "a mensagem".into(),
        },
        &mut st,
        &mut out,
    );
    project(
        UiEvent::UserMessageAdded {
            text: "antes".into(),
        },
        &mut st,
        &mut out,
    );
    project(
        UiEvent::Notification {
            message: STEER_LIMIT.into(),
        },
        &mut st,
        &mut out,
    );
    let out_now = no_beats(std::mem::take(&mut out));
    assert_eq!(
        out_now,
        [
            AgentEvent::Steered("antes".into()),
            AgentEvent::Requeue {
                text: "durante".into(),
                shown: false
            }
        ]
    );
    // Fim sem entregar: a confirmada volta (sai da conversa) e a pendente fica para o fim.
    project(
        UiEvent::QueuedUserAdded {
            text: "antes".into(),
            position: 0,
        },
        &mut st,
        &mut out,
    );
    assert_eq!(
        out,
        [AgentEvent::Requeue {
            text: "antes".into(),
            shown: true
        }]
    );
    assert_eq!(st.steers, ["terceira"]);
}

#[test]
fn a_paused_connection_asks_for_a_retry_until_the_run_moves_again() {
    use slim_core::ProviderPhase;
    let phase = |phase, label: &str| UiEvent::ProviderPhaseChanged {
        phase,
        label: label.into(),
        elapsed_ms: 0,
    };
    let (st, out) = feed(vec![
        phase(ProviderPhase::Connecting, "Connecting to provider"),
        phase(ProviderPhase::Connecting, "Connecting to provider"),
        phase(
            ProviderPhase::Connecting,
            "Conexão pausada · /retry para tentar novamente · Esc para cancelar · HTTP 529 overloaded",
        ),
        phase(
            ProviderPhase::Connecting,
            "Conexão pausada · /retry para tentar novamente · Esc para cancelar · HTTP 529 overloaded",
        ),
        phase(
            ProviderPhase::Connecting,
            "Retry solicitado · aguardando intervalo do provedor",
        ),
        phase(ProviderPhase::FirstSemantic, "Provider responding"),
    ]);
    assert!(!st.paused);
    assert_eq!(
        out,
        [
            AgentEvent::Activity("Conectando ao provedor".into()),
            AgentEvent::Paused(Some("HTTP 529 overloaded".into())),
            AgentEvent::Paused(None),
            AgentEvent::Activity("Retry solicitado · aguardando intervalo do provedor".into()),
            AgentEvent::Activity("O provedor está respondendo".into()),
        ],
        "o mesmo rótulo não se repete e a pausa some quando a execução anda"
    );
    assert_eq!(
        phase_label(ProviderPhase::PreparingTool, "Preparing tool · shell"),
        "Preparando ferramenta · shell"
    );
    assert_eq!(
        phase_label(
            ProviderPhase::PreparingTool,
            "Preparing tool · codemode · 1.2 KiB"
        ),
        "Preparando programa · 1.2 KiB"
    );
    assert_eq!(
        phase_label(ProviderPhase::PreparingTool, "Preparing tool · codemode"),
        "Preparando programa"
    );
    assert_eq!(paused_reason("Conexão pausada"), Some(String::new()));
    assert_eq!(paused_reason("Conectando"), None);
}

#[test]
fn the_context_estimate_fills_the_meter_once_per_change() {
    let est = |used, window| UiEvent::UsageEstimate {
        request_id: 1,
        context_tokens: used,
        context_window_tokens: window,
    };
    let (st, out) = feed(vec![
        est(10, 0),
        est(1_000, 200_000),
        est(1_000, 200_000),
        UiEvent::UsageEstimateForRun {
            run_id: 1,
            request_id: 2,
            context_tokens: 5_000,
            context_window_tokens: 200_000,
        },
    ]);
    assert_eq!(st.usage.context, (5_000, 200_000));
    assert_eq!(
        out,
        [
            AgentEvent::Context {
                used: 1_000,
                window: 200_000
            },
            AgentEvent::Context {
                used: 5_000,
                window: 200_000
            }
        ],
        "janela desconhecida não conta"
    );
}

static POOL_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Serializa testes que mutam os estáticos globais `POOL`/`LIVE_CONTEXT` e garante limpeza em `Drop`.
struct PoolTestGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    ids: Vec<u64>,
    ctx_keys: Vec<(PathBuf, String)>,
}

impl PoolTestGuard {
    fn new() -> Self {
        let guard = POOL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Self {
            _lock: guard,
            ids: Vec::new(),
            ctx_keys: Vec::new(),
        }
    }

    fn track_id(&mut self, id: u64) {
        self.ids.push(id);
    }

    fn track_ctx(&mut self, cwd: PathBuf, session: String) {
        self.ctx_keys.push((cwd, session));
    }
}

impl Drop for PoolTestGuard {
    fn drop(&mut self) {
        if !self.ids.is_empty() {
            let mut pool = lock(&POOL);
            for id in &self.ids {
                pool.remove(id);
            }
            recount_jobs(&pool);
        }
        if !self.ctx_keys.is_empty() {
            let mut ctx = lock(&LIVE_CONTEXT);
            for k in &self.ctx_keys {
                ctx.remove(k);
            }
        }
    }
}

#[test]
fn idle_engines_retire_past_the_limit_oldest_first_and_never_with_a_job() {
    let mut g = PoolTestGuard::new();
    // Entradas falsas no conjunto global, com números que nenhum motor de verdade usa.
    let base = u64::MAX - 100;
    let now = Instant::now();
    let mut rxs = Vec::new();
    {
        let mut pool = lock(&POOL);
        for i in 0..(MAX_IDLE as u64 + 2) {
            let (tx, rx) = channel();
            rxs.push(rx);
            let at = now.checked_sub(Duration::from_secs(100 - i)).unwrap_or(now);
            let job_list = if i == 0 {
                vec![job("job_1", "running")]
            } else {
                Vec::new()
            };
            // O 1 teve um job que acabou de terminar (o despertar pode estar vindo); o 4 tem a
            // saída de um `!` esperando a próxima mensagem.
            let job_ended = (i == 1).then_some(now);
            g.track_id(base + i);
            pool.insert(
                base + i,
                HostEntry {
                    tx: Some(tx),
                    key: EngineKey::of(&req(None, Autonomy::Full, "", "")),
                    cwd: PathBuf::from("/teste-ocioso"),
                    session: Some(format!("s{i}")),
                    idle_since: Some(at),
                    jobs: usize::from(i == 0),
                    job_list,
                    job_ended,
                    shell_notes: i == 4,
                    ..HostEntry::default()
                },
            );
        }
    }
    // O último a ficar parado confere o limite: o mais antigo tem job e o seguinte espera o
    // despertar; fecham os dois depois deles.
    mark_idle(base + MAX_IDLE as u64 + 1, now);
    let closed: Vec<u64> = lock(&POOL)
        .iter()
        .filter(|(k, e)| **k >= base && e.tx.is_none())
        .map(|(k, _)| *k - base)
        .collect();
    assert_eq!(closed, [2, 3]);
    assert!(matches!(rxs[2].try_recv(), Ok(HostMsg::Shutdown)));
    assert!(rxs[1].try_recv().is_err());
    assert_eq!(jobs(Path::new("/teste-ocioso"), "s0").len(), 1);
    // O login mudou: o parado sem nada a perder fecha; os outros ficam marcados para depois.
    retire_idle_where(|k, _| k >= base);
    let pool = lock(&POOL);
    for keep in [0, 1, 4] {
        assert!(
            pool[&(base + keep)].tx.is_some() && pool[&(base + keep)].stale,
            "{keep}"
        );
    }
    assert!(pool[&(base + 5)].tx.is_none());
}

#[test]
fn cache_value_aware_eviction_preserves_warm_kv_cache_over_newer_cold_idle() {
    let mut g = PoolTestGuard::new();
    let base = u64::MAX - 200;
    let now = Instant::now();
    let mut rxs = Vec::new();
    {
        let mut pool = lock(&POOL);
        for i in 0..(MAX_IDLE as u64 + 1) {
            let (tx, rx) = channel();
            rxs.push(rx);
            // Entry 0 is oldest by `idle_since`, but holds a warm 80k KV-cache prefix.
            // Entry 1 is newer by `idle_since`, but cold (0 cached prefix tokens).
            let idle_at = now.checked_sub(Duration::from_secs(60 - i)).unwrap_or(now);
            let cached_prefix = if i == 0 { 80_000 } else { 0 };
            g.track_id(base + i);
            pool.insert(
                base + i,
                HostEntry {
                    tx: Some(tx),
                    key: EngineKey::of(&req(None, Autonomy::Full, "", "")),
                    cwd: PathBuf::from("/teste-kv-evict"),
                    session: Some(format!("kv{i}")),
                    idle_since: Some(idle_at),
                    last_provider_activity: Some(
                        now.checked_sub(Duration::from_secs(30)).unwrap_or(now),
                    ),
                    cached_prefix_tokens: cached_prefix,
                    ..HostEntry::default()
                },
            );
        }
    }
    mark_idle(base + MAX_IDLE as u64, now);
    {
        let pool = lock(&POOL);
        assert!(
            pool[&base].tx.is_some(),
            "warm 80k KV-cache engine must be preserved"
        );
        assert!(
            pool[&(base + 1)].tx.is_none(),
            "cold idle engine must be evicted first"
        );
    }
}

fn job(id: &str, state: &str) -> ShellJobInfo {
    ShellJobInfo {
        id: id.into(),
        command: "sleep 9".into(),
        origin: "user".into(),
        state: state.into(),
        elapsed_ms: 2_500,
        exit_code: None,
        output_bytes: 0,
    }
}

fn admission(n: u64) -> PromptAdmission {
    PromptAdmission {
        id: PromptId(n),
        generation: PromptGeneration(0),
        origin: PromptOrigin::Direct,
    }
}

/// Uma mensagem esperando o Slim confirmar o modo e `images` imagens.
fn gated(mode: Option<OperatingMode>, images: usize) -> State {
    let a = admission(7);
    State {
        admission: Some(a),
        gate: Some(Gate {
            mode,
            images,
            refused: false,
            prompt: Some(UiCommand::PreparePrompt {
                prompt: "oi".into(),
                admission: a,
            }),
            since: Instant::now(),
        }),
        ..State::default()
    }
}

fn feed_into(mut st: State, events: Vec<UiEvent>) -> (State, Vec<AgentEvent>) {
    let mut out = Vec::new();
    for ev in events {
        project(ev, &mut st, &mut out);
    }
    (st, out)
}

#[test]
fn the_message_goes_only_after_the_mode_and_the_images_are_confirmed() {
    let prepare = UiCommand::PreparePrompt {
        prompt: "oi".into(),
        admission: admission(7),
    };
    let (st, _) = feed_into(
        gated(Some(OperatingMode::Plan), 1),
        vec![UiEvent::ModeChanged {
            mode: OperatingMode::Auto,
        }],
    );
    assert!(
        st.cmds.is_empty() && st.gate.is_some(),
        "outro modo não confirma"
    );
    let (st, _) = feed_into(
        gated(Some(OperatingMode::Plan), 1),
        vec![UiEvent::ModeChanged {
            mode: OperatingMode::Plan,
        }],
    );
    assert!(st.cmds.is_empty(), "falta a imagem");
    let (st, out) = feed_into(
        st,
        vec![UiEvent::AttachmentsChanged {
            labels: vec!["a.png".into()],
        }],
    );
    assert_eq!(st.cmds, [prepare]);
    assert!(st.gate.is_none() && st.end.is_none() && out.is_empty());
    assert_eq!(
        (st.mode, st.attached.as_deref()),
        (Some(OperatingMode::Plan), Some(&["a.png".to_string()][..]))
    );
    // A imagem recusada encerra a mensagem com o motivo, sem mandar.
    let (st, out) = feed_into(
        gated(None, 1),
        vec![UiEvent::Notification {
            message: "image: arquivo grande".into(),
        }],
    );
    assert!(st.cmds.is_empty() && st.end == Some(End::Failed));
    assert_eq!(
        out,
        [AgentEvent::Error(
            "O Slim não anexou a imagem da mensagem: image: arquivo grande".into()
        )]
    );
    // Ocupado (um job acordou o agente): conta as respostas e não manda; a mensagem espera.
    let (st, out) = feed_into(
        gated(Some(OperatingMode::Auto), 1),
        vec![
            UiEvent::Notification {
                message: BUSY_MODE.into(),
            },
            UiEvent::Notification {
                message: BUSY.into(),
            },
        ],
    );
    assert!(
        st.busy && st.gate.is_none() && st.cmds.is_empty() && st.end.is_none() && out.is_empty()
    );
    // Um aviso comum durante a espera é só um aviso.
    let (st, out) = feed_into(
        gated(None, 1),
        vec![UiEvent::Notification {
            message: "MCP pronto".into(),
        }],
    );
    assert!(st.gate.is_some() && out == [AgentEvent::Raw("MCP pronto".into())]);
}

#[test]
fn the_prompt_answers_follow_only_its_own_admission() {
    let mine = admission(7);
    let base = || State {
        admission: Some(mine),
        ..State::default()
    };
    let busy = UiEvent::PromptPreparationFailed {
        admission: mine,
        message: BUSY_PROMPT.into(),
    };
    let (st, out) = feed_into(base(), vec![busy.clone()]);
    assert!(
        st.busy && st.end.is_none() && out.is_empty(),
        "ocupado com outra execução: espera"
    );
    // A mensagem já começou: a mesma recusa é um erro dela.
    let started = UiEvent::PromptRunStarted {
        admission: mine,
        run_id: 1,
        max_mutating_tool_calls: 0,
        max_read_tool_calls: 0,
        max_turns: 0,
    };
    let (st, _) = feed_into(base(), vec![started, busy]);
    assert!(st.ours && st.end == Some(End::Failed));
    let (st, out) = feed_into(
        base(),
        vec![UiEvent::PromptPreparationFailed {
            admission: mine,
            message: "@x: fora do workspace".into(),
        }],
    );
    assert!(
        st.end == Some(End::Failed) && out == [AgentEvent::Error("@x: fora do workspace".into())]
    );
    // De outra mensagem: não é com esta.
    let (st, out) = feed_into(
        base(),
        vec![
            UiEvent::PromptPreparationFailed {
                admission: admission(8),
                message: "x".into(),
            },
            UiEvent::PromptPreparationCancelled {
                admission: admission(8),
            },
        ],
    );
    assert!(st.end.is_none() && out.is_empty());
    let (st, _) = feed_into(
        base(),
        vec![UiEvent::PromptPreparationCancelled { admission: mine }],
    );
    assert_eq!(st.end, Some(End::Cancelled));
    // Skill sem tarefa: o motivo é o aviso seguinte.
    let (st, out) = feed_into(
        base(),
        vec![
            UiEvent::PromptPreparationHandled {
                admission: mine,
                restore_draft: None,
            },
            UiEvent::Notification {
                message: "Use /revisar TAREFA".into(),
            },
        ],
    );
    assert!(
        st.end == Some(End::Failed) && out == [AgentEvent::Error("Use /revisar TAREFA".into())]
    );
    // As respostas a um pedido de parada que chegou tarde não aparecem.
    let (_, out) = feed(vec![UiEvent::Notification {
        message: "No prompt preparation is active".into(),
    }]);
    assert!(out.is_empty());
}

#[test]
fn the_last_line_of_a_running_tool_is_the_activity_until_its_output_arrives() {
    let (b, c) = tool("t1");
    let progress = |p: &str| UiEvent::ToolProgress {
        batch_id: b.clone(),
        call_id: c.clone(),
        name: "shell".into(),
        preview: p.into(),
        content_handle: None,
    };
    let (_, out) = feed(vec![
        UiEvent::ToolStarted {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            arguments_summary: "command=cargo build".into(),
        },
        progress("  Compiling a  "),
        progress("   "),
        UiEvent::ToolOutput {
            batch_id: b.clone(),
            call_id: c.clone(),
            name: "shell".into(),
            output: "ok".into(),
            content_handle: None,
        },
        progress("exit 0"),
    ]);
    let acts: Vec<_> = out
        .iter()
        .filter(|e| matches!(e, AgentEvent::Activity(_)))
        .collect();
    assert_eq!(acts, [&AgentEvent::Activity("shell: Compiling a".into())]);
    // Sem a chamada começada (veio depois do fim), nada muda.
    let (_, out) = feed(vec![progress("tarde")]);
    assert_eq!(out, [AgentEvent::Beat]);
}

#[test]
fn a_person_shell_command_ends_when_slim_says_it_finished() {
    let (b, c) = tool("u1");
    let shell = || State {
        shell: ShellState {
            pending: Some(3),
            ..ShellState::default()
        },
        ..State::default()
    };
    let (st, out) = feed_into(
        shell(),
        vec![
            UiEvent::ToolStarted {
                batch_id: b.clone(),
                call_id: c.clone(),
                name: "shell".into(),
                arguments_summary: "! ls -la".into(),
            },
            UiEvent::ToolEnded {
                batch_id: b,
                call_id: c,
                name: "shell".into(),
                success: true,
                duration_ms: 1,
            },
            UiEvent::UserShellFinished { request_id: 9 },
        ],
    );
    assert!(st.end.is_none(), "o fim de outro pedido não conta");
    assert_eq!(
        no_beats(out)[0],
        AgentEvent::ToolStart {
            id: "u1".into(),
            name: "shell".into(),
            input: r#"{"command":"ls -la"}"#.into()
        }
    );
    let (st, out) = feed_into(st, vec![UiEvent::UserShellFinished { request_id: 3 }]);
    assert!(st.end == Some(End::Completed) && st.shell.pending.is_none());
    assert_eq!(
        st.shell.notes,
        Some(true),
        "a saída espera a próxima mensagem dentro do motor"
    );
    assert_eq!(
        out,
        [AgentEvent::Done {
            summary: String::new(),
            is_error: false
        }]
    );
    // Sem ter rodado: o aviso de antes é o motivo.
    let (st, out) = feed_into(
        shell(),
        vec![
            UiEvent::Notification {
                message: "! commands require Auto mode".into(),
            },
            UiEvent::UserShellFinished { request_id: 3 },
        ],
    );
    assert!(
        st.end == Some(End::Failed)
            && out == [AgentEvent::Error("! commands require Auto mode".into())]
    );
}

#[test]
fn job_output_and_the_mcp_list_become_notices() {
    let output = slim_core::runtime::ShellJobOutput {
        text: "fim".into(),
        start_offset: 0,
        output_bytes: 3,
        next_offset: 3,
        truncated: false,
        log_path: None,
    };
    let ready = McpServerView {
        name: "docs".into(),
        transport: "stdio",
        status: McpStatusView::Ready,
        tools: Some(1),
        ..McpServerView::default()
    };
    let auth = McpServerView {
        name: "web".into(),
        transport: "http",
        status: McpStatusView::NeedsAuth,
        error: Some("401\nmais".into()),
        ..McpServerView::default()
    };
    let (st, _) = feed(vec![
        UiEvent::JobOutput {
            id: "job_1".into(),
            offset: None,
            before: None,
            output: Box::new(output),
        },
        UiEvent::McpServersChanged {
            servers: vec![ready, auth],
        },
        UiEvent::JobsChanged {
            jobs: vec![job("job_1", "running")],
        },
        UiEvent::McpAuthorization {
            name: "web".into(),
            url: String::from("https://exemplo.invalid/auth").into(),
            browser_opened: false,
        },
    ]);
    assert_eq!(
        st.notices,
        [
            Notice::JobOutput {
                id: "job_1".into(),
                command: String::new(),
                text: "fim".into()
            },
            Notice::McpLogin {
                name: "web".into(),
                url: "https://exemplo.invalid/auth".into(),
                opened: false
            },
        ]
    );
    assert_eq!(
        st.mcp.as_deref(),
        Some(
            "Servidores MCP:\n• docs (stdio) · conectado · 1 ferramenta\n• web (http) · precisa entrar (/mcp login NOME) · 401"
        )
    );
    assert_eq!(st.jobs.as_ref().map(Vec::len), Some(1));
    assert_eq!(
        mcp_lines(&[]),
        "Nenhum servidor MCP configurado para este projeto."
    );
}

#[test]
fn a_message_goes_to_the_live_engine_even_with_an_older_one_still_closing() {
    let mut g = PoolTestGuard::new();
    // Números que nenhum motor de verdade usa; o que fecha vem antes na ordem do conjunto.
    let (closing, live) = (u64::MAX - 300, u64::MAX - 299);
    g.track_id(closing);
    g.track_id(live);
    let cwd = PathBuf::from("/teste-motor-duplicado");
    let mut base = req(Some("s-dup"), Autonomy::Full, "", "oi");
    base.cwd = cwd.clone();
    let (tx, rx) = channel();
    {
        let mut pool = lock(&POOL);
        let entry = |tx| HostEntry {
            tx,
            key: EngineKey::of(&base),
            cwd: cwd.clone(),
            session: Some("s-dup".into()),
            config: config_stamp(&cwd),
            ..HostEntry::default()
        };
        pool.insert(closing, entry(None));
        pool.insert(live, entry(Some(tx)));
    }
    let (handle, sub) = pair();
    open(base.clone(), HostMsg::Prompt { req: base, sub });
    assert!(
        matches!(rx.try_recv(), Ok(HostMsg::Prompt { .. })),
        "foi para o motor vivo, sem abrir outro"
    );
    drop(handle);
}

#[test]
fn a_changed_slim_toml_reloads_the_mcp_once_on_an_engine_with_jobs_running() {
    let mut g = PoolTestGuard::new();
    let id = u64::MAX - 298;
    g.track_id(id);
    let cwd = PathBuf::from("/teste-config-mudou");
    let mut base = req(Some("s-cfg"), Autonomy::Full, "", "oi");
    base.cwd = cwd.clone();
    let (tx, rx) = channel();
    let (commands, sent) = channel();
    let old = ConfigStamp([Some((SystemTime::UNIX_EPOCH, 1)), None]);
    lock(&POOL).insert(
        id,
        HostEntry {
            tx: Some(tx),
            commands: Some(commands),
            key: EngineKey::of(&base),
            cwd: cwd.clone(),
            session: Some("s-cfg".into()),
            jobs: 1,
            config: old,
            ..HostEntry::default()
        },
    );
    let mut warned = Vec::new();
    for _ in 0..2 {
        let (handle, sub) = pair();
        open(
            base.clone(),
            HostMsg::Prompt {
                req: base.clone(),
                sub,
            },
        );
        assert!(
            matches!(rx.try_recv(), Ok(HostMsg::Prompt { .. })),
            "o motor com job fica"
        );
        warned.push(
            handle
                .rx
                .try_iter()
                .any(|e| matches!(e, AgentEvent::Raw(t) if t.starts_with("O slim.toml mudou"))),
        );
    }
    assert_eq!(warned, [true, false], "avisa uma vez");
    assert_eq!(
        sent.try_iter().collect::<Vec<_>>(),
        [UiCommand::McpRefresh],
        "recarrega o MCP uma vez"
    );
}

#[test]
fn a_message_waiting_for_a_run_comes_back_to_the_queue_when_it_does_not_go() {
    let (handle, sub) = pair();
    let mut run = Run::new(sub, State::default());
    let sub = run.sub.take().unwrap();
    run.after = Some(req(None, Autonomy::Full, "", "depois"));
    // Parada pela pessoa, a mensagem que ela mandou com a execução fora de vista não volta.
    requeue(&mut run, &sub, false);
    assert!(handle.rx.try_recv().is_err() && run.after.is_some());
    // Escrita com a execução do job à vista, ou o motor caiu: volta para a fila do app.
    run.queued = true;
    requeue(&mut run, &sub, false);
    assert_eq!(
        handle.rx.try_recv(),
        Ok(AgentEvent::Requeue {
            text: "depois".into(),
            shown: true
        })
    );
    assert!(run.after.is_none());
    run.after = Some(req(None, Autonomy::Full, "", "outra"));
    run.queued = false;
    requeue(&mut run, &sub, true);
    assert_eq!(
        handle.rx.try_recv(),
        Ok(AgentEvent::Requeue {
            text: "outra".into(),
            shown: true
        })
    );
    // As em trânsito que o Slim não entregou voltam antes, na ordem em que foram escritas.
    run.st.steers.push_back("mandada".into());
    run.st.steer_backlog.push("guardada".into());
    run.after = Some(req(None, Autonomy::Full, "", "depois"));
    requeue(&mut run, &sub, false);
    assert_eq!(
        handle.rx.try_iter().collect::<Vec<_>>(),
        [
            AgentEvent::Requeue {
                text: "mandada".into(),
                shown: false
            },
            AgentEvent::Requeue {
                text: "guardada".into(),
                shown: false
            }
        ]
    );
    assert!(run.st.steers.is_empty() && run.st.steer_backlog.is_empty() && run.after.is_some());
    sub.finish(None);
}

#[test]
fn a_message_in_transit_does_not_go_after_the_run_ended() {
    let mut st = State::default();
    let mut out = Vec::new();
    // Antes de começar: guardada para quando começar.
    steer(&mut st, "antes".into());
    assert!(st.cmds.is_empty() && st.steer_backlog == ["antes"]);
    project(UiEvent::run_started(1), &mut st, &mut out);
    assert_eq!(
        take_commands(&mut st),
        [UiCommand::Steer("antes".into())],
        "com a execução em curso, vai"
    );
    // Escrita na mesma volta em que o Slim terminou: não vai (seria respondida sem execução).
    steer(&mut st, "tarde".into());
    st.cmds.push(UiCommand::McpRefresh);
    project(UiEvent::RunCompleted { run_id: 1 }, &mut st, &mut out);
    assert_eq!(
        take_commands(&mut st),
        [UiCommand::McpRefresh],
        "os outros comandos vão"
    );
    assert_eq!(st.steer_backlog, ["tarde"]);
    assert_eq!(st.steers, ["antes"]);
    // No fim, as duas voltam para a fila do app.
    let (handle, sub) = pair();
    let mut run = Run::new(sub, st);
    let sub = run.sub.take().unwrap();
    requeue(&mut run, &sub, false);
    assert_eq!(
        handle.rx.try_iter().collect::<Vec<_>>(),
        [
            AgentEvent::Requeue {
                text: "antes".into(),
                shown: false
            },
            AgentEvent::Requeue {
                text: "tarde".into(),
                shown: false
            }
        ]
    );
    sub.finish(None);
}

#[test]
fn the_config_stamp_changes_when_the_project_slim_toml_changes() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-config-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let before = config_stamp(&dir);
    assert_eq!(config_stamp(&dir), before, "sem mudança, a mesma impressão");
    let file = slim_cli::project_config_path(&dir);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "[mcp]\n").unwrap();
    let written = config_stamp(&dir);
    assert_ne!(written, before, "o slim.toml do projeto apareceu");
    std::fs::write(&file, "[mcp]\n# outro\n").unwrap();
    assert_ne!(config_stamp(&dir), written, "o tamanho mudou");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_commands_are_the_ones_of_the_terminal() {
    assert_eq!(mcp_command("/mcp"), Ok(UiCommand::McpRefresh));
    assert_eq!(mcp_command("/mcp list"), Ok(UiCommand::McpRefresh));
    assert_eq!(
        mcp_command("/mcp trust"),
        Ok(UiCommand::McpTrust {
            trust: true,
            name: None
        })
    );
    assert_eq!(
        mcp_command("/mcp untrust docs"),
        Ok(UiCommand::McpTrust {
            trust: false,
            name: Some("docs".into())
        })
    );
    assert_eq!(
        mcp_command("/mcp  login  web "),
        Ok(UiCommand::McpLogin {
            name: "web".into(),
            redirect_url: None
        })
    );
    assert_eq!(
        mcp_command("/mcp logout web"),
        Ok(UiCommand::McpLogout { name: "web".into() })
    );
    assert_eq!(
        mcp_command("/mcp reconnect web"),
        Ok(UiCommand::McpReconnect { name: "web".into() })
    );
    assert_eq!(
        mcp_command("/mcp enable web"),
        Ok(UiCommand::McpEnable {
            name: "web".into(),
            enabled: true
        })
    );
    assert_eq!(
        mcp_command("/mcp disable web"),
        Ok(UiCommand::McpEnable {
            name: "web".into(),
            enabled: false
        })
    );
    assert_eq!(
        mcp_command("/mcp login web https://x/cb"),
        Ok(UiCommand::McpLogin {
            name: "web".into(),
            redirect_url: Some("https://x/cb".into())
        })
    );
    assert_eq!(mcp_command("/mcp reload"), Ok(UiCommand::McpRefresh));
    assert_eq!(
        mcp_command("/mcp disconnect web"),
        Ok(UiCommand::McpDisconnect { name: "web".into() })
    );
    assert_eq!(
        mcp_command("/mcp remove web"),
        Ok(UiCommand::McpRemove { name: "web".into() })
    );
    assert_eq!(
        mcp_command("/mcp rm web"),
        Ok(UiCommand::McpRemove { name: "web".into() })
    );
    assert_eq!(
        mcp_command("/mcp add docs npx -y 'pacote com espaço' --global"),
        Ok(UiCommand::McpAdd {
            name: "docs".into(),
            command: Some("npx".into()),
            args: vec!["-y".into(), "pacote com espaço".into()],
            url: None,
            global: true
        })
    );
    assert_eq!(
        mcp_command("/mcp add web --url https://x/mcp"),
        Ok(UiCommand::McpAdd {
            name: "web".into(),
            command: None,
            args: Vec::new(),
            url: Some("https://x/mcp".into()),
            global: false
        })
    );
    assert!(
        mcp_command("/mcp add 'nome ruim' npx")
            .unwrap_err()
            .contains("Nome de servidor inválido")
    );
    assert!(
        mcp_command("/mcp add web \"sem fim")
            .unwrap_err()
            .starts_with("/mcp: ")
    );
    for bad in [
        "/mcp login",
        "/mcp enable",
        "/mcp ligar x",
        "/mcp login a b c",
        "/mcp remove",
        "/mcp disconnect a b",
        "/mcp add",
        "/mcp add web",
        "/mcp add web --url",
        "/mcp add web -x",
        "/mcp list a",
        "/mcpx",
        "/jobs",
    ] {
        assert!(mcp_command(bad).is_err(), "{bad:?}");
    }
}

/// O motor parado dorme até o próximo prazo dele, não em voltas curtas: e nunca dorme zero
/// (seria um laço sem pausa) nem além do teto.
#[test]
fn idle_engine_sleeps_until_its_next_deadline() {
    let now = Instant::now();
    let mut e = HostEntry {
        tx: Some(channel::<HostMsg>().0),
        ..HostEntry::default()
    };
    // Recém-parado, sem nada pendente: o prazo é o de ociosidade, bem além do teto.
    assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
    // Faltando pouco para o limite de ociosidade: acorda logo depois dele.
    if let Some(since) = now.checked_sub(IDLE_LIFE - Duration::from_millis(300)) {
        let w = idle_wait(&e, since, now);
        assert!(
            w > Duration::from_millis(300) && w < Duration::from_millis(400),
            "{w:?}"
        );
        assert!(!idle_expired(&e, since));
    }
    // Login mudado e um job que acabou há pouco: acorda quando o `WAKE_GRACE` vence.
    e.stale = true;
    e.job_ended = now.checked_sub(WAKE_GRACE - Duration::from_millis(500));
    if e.job_ended.is_some() {
        let w = idle_wait(&e, now, now);
        assert!(
            w > Duration::from_millis(500) && w < Duration::from_millis(600),
            "{w:?}"
        );
    }
    // Prazo vencido, mas o motor fica por outro motivo (job rodando): espera o teto, nunca zero.
    e.job_ended = now.checked_sub(WAKE_GRACE + Duration::from_secs(1));
    e.jobs = 1;
    assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
    // Login mudado com job rodando e nenhum terminado: só o `WakeSignal` muda isso.
    e.job_ended = None;
    assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
}

#[test]
fn an_engine_waits_for_the_wake_of_a_job_that_just_ended() {
    let live = || HostEntry {
        tx: Some(channel::<HostMsg>().0),
        ..HostEntry::default()
    };
    let mut e = live();
    note_jobs(&mut e, &[job("job_1", "running"), job("job_2", "exited")]);
    assert_eq!(
        (e.jobs, e.job_ended.is_none()),
        (1, true),
        "só os que rodam contam"
    );
    assert!(!closable(&e));
    // O job terminou: o despertar do agente pode estar a caminho, então o motor não fecha,
    // nem com o login mudado.
    note_jobs(&mut e, &[job("job_1", "exited")]);
    assert!(e.jobs == 0 && e.job_ended.is_some());
    e.stale = true;
    assert!(!closable(&e) && !idle_expired(&e, Instant::now()));
    // Passada a espera, fecha.
    e.job_ended = Instant::now().checked_sub(WAKE_GRACE + Duration::from_secs(1));
    assert!(closable(&e) && idle_expired(&e, Instant::now()));
    // A mesma conta sem fim de job não marca nada; a saída de um `!` esperando também segura.
    let mut e = live();
    note_jobs(&mut e, &[]);
    assert!(e.job_ended.is_none() && closable(&e));
    e.shell_notes = true;
    e.stale = true;
    assert!(!closable(&e) && !idle_expired(&e, Instant::now()));
    // Subagente em segundo plano ainda vivo também segura o motor.
    let mut e = HostEntry {
        subagents: 1,
        stale: true,
        ..live()
    };
    assert!(!closable(&e) && !idle_expired(&e, Instant::now()));
    e.subagents = 0;
    assert!(closable(&e) && idle_expired(&e, Instant::now()));
    // O motor já fechando não fecha de novo.
    let mut e = HostEntry {
        stale: true,
        ..HostEntry::default()
    };
    assert!(!idle_expired(&e, Instant::now()));
    // Ociosidade: conta do fim do último job, se ele acabou depois de o motor parar.
    e.tx = Some(channel::<HostMsg>().0);
    e.stale = false;
    let now = Instant::now();
    if let Some(long_ago) = now.checked_sub(IDLE_LIFE + Duration::from_secs(10)) {
        assert!(idle_expired(&e, long_ago), "parado há mais que o limite");
        e.job_ended = now.checked_sub(WAKE_GRACE + Duration::from_secs(1));
        assert!(
            !idle_expired(&e, long_ago),
            "o job acabou há pouco: a conta recomeça dali"
        );
    }
}

#[test]
fn the_idle_engine_follows_the_mode_of_the_conversation() {
    let mut m = Modes::new(OperatingMode::Auto);
    assert_eq!(
        m.switch_for(OperatingMode::Auto),
        None,
        "no mesmo modo, nada a mandar"
    );
    assert_eq!(m.sync(), None);
    // A pessoa trocou para Planejar com o motor parado: ele troca já, uma vez.
    m.want = Some(OperatingMode::Plan);
    assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::Plan)));
    assert_eq!(m.sync(), None, "esperando a confirmação");
    // Um comando do automático com a troca no caminho: outro SetMode antes dele (o canal é FIFO).
    assert_eq!(
        m.switch_for(OperatingMode::Auto),
        Some(UiCommand::SetMode(OperatingMode::Auto))
    );
    m.confirmed(OperatingMode::Plan);
    assert_eq!(m.sync(), None, "o último pedido ainda vai ser confirmado");
    m.confirmed(OperatingMode::Auto);
    assert_eq!((m.now, m.sent), (OperatingMode::Auto, None));
    assert_eq!(m.sync(), None);
    // Recusado (o motor estava ocupado com uma execução que começou sozinho): pede de novo.
    m.want = Some(OperatingMode::ReadOnly);
    assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::ReadOnly)));
    m.settled();
    assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::ReadOnly)));
}

#[test]
fn modes_and_commands_go_only_to_the_live_engine_of_the_conversation() {
    let mut g = PoolTestGuard::new();
    let cwd = PathBuf::from("/teste-modo-vivo");
    let id = u64::MAX - 1000;
    g.track_id(id);
    let (tx, rx) = channel();
    lock(&POOL).insert(
        id,
        HostEntry {
            tx: Some(tx),
            cwd: cwd.clone(),
            session: Some("s-modo".into()),
            ..HostEntry::default()
        },
    );
    assert!(set_mode(&cwd, "s-modo", OperatingMode::Plan));
    assert!(matches!(
        rx.try_recv(),
        Ok(HostMsg::Mode(OperatingMode::Plan))
    ));
    assert!(job_control(
        &cwd,
        "s-modo",
        "job_1",
        true,
        OperatingMode::Auto
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(HostMsg::Command {
            base: None,
            command: UiCommand::JobControl {
                interrupt: true,
                ..
            },
            mode: Some(OperatingMode::Auto)
        })
    ));
    assert!(job_output(&cwd, "s-modo", "job_1"));
    assert!(matches!(
        rx.try_recv(),
        Ok(HostMsg::Command {
            command: UiCommand::JobOutput { .. },
            mode: None,
            ..
        })
    ));
    assert!(compact_live(&cwd, "s-modo", "curto".into()));
    assert!(matches!(
        rx.try_recv(),
        Ok(HostMsg::Command {
            command: UiCommand::Compact { .. },
            mode: None,
            ..
        })
    ));
    assert!(
        !set_mode(&cwd, "outra", OperatingMode::Plan),
        "sem motor aberto"
    );
    lock(&POOL).get_mut(&id).unwrap().tx = None;
    assert!(
        !set_mode(&cwd, "s-modo", OperatingMode::Auto),
        "o motor que está fechando não recebe"
    );
    lock(&POOL).remove(&id);
}

#[test]
fn the_end_with_open_tasks_says_how_many_are_left() {
    use slim_tui::api::TodoItemStatus::*;
    let list = todos(&[
        ("ler", Completed),
        ("editar", InProgress),
        ("testar", Blocked),
        ("x", Cancelled),
    ]);
    let (_, out) = feed(vec![
        UiEvent::run_started(1),
        list.clone(),
        UiEvent::RunCompleted { run_id: 1 },
    ]);
    let n = out.len();
    assert_eq!(
        out[n - 2],
        AgentEvent::Raw(
            "Execução encerrada; 2 tarefa(s) registrada(s) continuam pendentes.".into()
        ),
        "{out:?}"
    );
    assert!(matches!(
        out[n - 1],
        AgentEvent::Done {
            is_error: false,
            ..
        }
    ));
    // Tudo feito, ou o fim de um /compact: só o fim.
    let (_, out) = feed(vec![
        UiEvent::run_started(1),
        todos(&[("ler", Completed), ("x", Cancelled)]),
        UiEvent::RunCompleted { run_id: 1 },
    ]);
    assert!(
        !out.iter().any(|e| matches!(e, AgentEvent::Raw(_))),
        "{out:?}"
    );
    let (_, out) = feed_into(
        State {
            compact: true,
            ..State::default()
        },
        vec![
            UiEvent::run_started(1),
            list,
            UiEvent::RunCompleted { run_id: 1 },
        ],
    );
    assert!(
        !out.iter().any(|e| matches!(e, AgentEvent::Raw(_))),
        "{out:?}"
    );
}

#[test]
fn a_new_assistant_turn_is_a_new_message() {
    let delta = |t: &str| UiEvent::AssistantDelta { text: t.into() };
    let (_, out) = feed(vec![
        delta("a"),
        delta("b"),
        UiEvent::AssistantEnded,
        delta(""),
        delta("c"),
        delta("d"),
    ]);
    let td = |t: &str| AgentEvent::TextDelta(t.into());
    assert_eq!(
        no_beats(out),
        [
            td("a"),
            td("b"),
            td(""),
            AgentEvent::Text("c".into()),
            td("d")
        ]
    );
}

#[test]
fn the_refusals_that_need_recovery_are_recognized() {
    let torn = "O Slim não iniciou: durable resume: resume requires explicit recovery before using a torn durable session tail";
    assert_eq!(recovery_needed(torn), Some(Recovery::Repair));
    assert_eq!(
        recovery_needed(
            "resume requires explicit recovery before appending to a session without a final separator"
        ),
        Some(Recovery::Repair)
    );
    let pending = "resume requires an explicit decision for existing pending, claimed, or suspended durable work; inspect prior effects, then use Slim --headless --recover PATH --abandon-pending to abandon without replay";
    assert_eq!(recovery_needed(pending), Some(Recovery::AbandonPending));
    for other in [
        "resume preflight failed: No such file or directory",
        "resume rejected invalid durable session: x",
        "",
    ] {
        assert_eq!(recovery_needed(other), None, "{other:?}");
    }
    assert!(
        recover_session(Path::new("/proj"), "../fora", false)
            .unwrap_err()
            .contains("inválido")
    );
}

#[test]
fn images_leave_the_text_and_other_mentions_stay_for_slim() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-anexos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (proj, fora) = (dir.join("proj"), dir.join("fora"));
    std::fs::create_dir_all(proj.join("src")).unwrap();
    std::fs::create_dir_all(&fora).unwrap();
    for f in [
        proj.join("tela.png"),
        proj.join("minha foto.JPG"),
        proj.join("src/a.rs"),
        proj.join("meu arquivo.txt"),
        fora.join("b.txt"),
        fora.join("c.webp"),
    ] {
        std::fs::write(f, b"x").unwrap();
    }
    let c_webp = fora.join("c.webp");
    let prompt = format!(
        "veja (@tela.png), @minha foto.JPG e @{}; leia @src/a.rs, @meu arquivo.txt, @../fora/b.txt, @{} e @nada.png e mail@x.png",
        c_webp.display(),
        fora.join("b.txt").display()
    );
    let a = split_attachments(&proj, &prompt);
    assert_eq!(
        a.images,
        [proj.join("tela.png"), proj.join("minha foto.JPG"), c_webp]
    );
    assert_eq!(
        a.text,
        format!(
            "veja ([imagem: tela.png]), [imagem: minha foto.JPG] e [imagem: c.webp]; leia @src/a.rs, @meu arquivo.txt, @../fora/b.txt, @{} e @nada.png e mail@x.png",
            fora.join("b.txt").display()
        )
    );
    assert_eq!(a.notes.len(), 3, "{:?}", a.notes);
    assert!(a.notes[0].starts_with("meu arquivo.txt tem espaço no nome"));
    assert!(a.notes[1].starts_with("../fora/b.txt está fora da pasta do projeto"));
    assert!(a.notes[2].contains("fora/b.txt está fora da pasta do projeto"));
    // Sem `@` de arquivo, o texto segue igual (só sem os espaços das pontas).
    assert_eq!(
        split_attachments(&proj, "  @todos olhem  ").text,
        "@todos olhem"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn images_are_checked_before_the_message_goes() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-imagens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ok.png"), b"png").unwrap();
    std::fs::write(dir.join("vazia.png"), b"").unwrap();
    std::fs::File::create(dir.join("grande.png"))
        .unwrap()
        .set_len(slim_cli::MAX_IMAGE_BYTES + 1)
        .unwrap();
    assert_eq!(check_images(&dir, "veja @ok.png"), Ok(()));
    assert!(
        check_images(&dir, "@vazia.png")
            .unwrap_err()
            .contains("está vazia")
    );
    assert!(
        check_images(&dir, "@grande.png")
            .unwrap_err()
            .contains("MiB")
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("ok.png"), dir.join("atalho.png")).unwrap();
        assert!(
            check_images(&dir, "@atalho.png")
                .unwrap_err()
                .contains("arquivo comum")
        );
    }
    let many = (0..=MAX_IMAGES)
        .map(|_| "@ok.png")
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        check_images(&dir, &many)
            .unwrap_err()
            .contains("no máximo 8")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_project_skills_follow_the_slash_rule_of_the_terminal() {
    assert!(slash_skill_name("revisar-pr") && slash_skill_name("a.b_c"));
    for bad in ["", "com espaço", "a/b", "compact", "swarm!"] {
        assert!(!slash_skill_name(bad), "{bad:?}");
    }
    assert!(!slash_skill_name(&"x".repeat(129)));
    let dir = std::env::temp_dir().join(format!("slim-desktop-skills-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, about) in [
        ("revisar", "Revisa as mudanças\ncom calma"),
        ("compact", "nativo"),
    ] {
        let d = dir.join(".slim").join("skills").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: {}\n---\ncorpo\n",
                about.replace('\n', " ")
            ),
        )
        .unwrap();
    }
    let skills = workspace_skills(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        skills.contains(&(
            "revisar".to_string(),
            "Revisa as mudanças com calma".to_string()
        )),
        "{skills:?}"
    );
    assert!(
        !skills.iter().any(|(n, _)| n == "compact"),
        "comando do Slim não vira skill: {skills:?}"
    );
    assert!(workspace_skills(Path::new("/caminho/que/nao/existe")).is_empty());
}

#[test]
fn a_cold_resume_goes_on_only_after_slim_restores_the_same_session() {
    let note = |m: &str| UiEvent::Notification { message: m.into() };
    let restored = |id: &str| UiEvent::SessionRestored {
        session_id: SessionId(id.into()),
        cwd: "/proj".into(),
        messages: Vec::new(),
        skill_names: Vec::new(),
    };
    assert_eq!(resume_event(restored("s1"), "s1", false), Resume::Restored);
    assert_eq!(resume_event(note(RESUMED), "s1", true), Resume::Closed);
    // As recusas do Slim: a sessão não vira outra, calada.
    for refusal in [
        "Sessão não encontrada neste diretório",
        "A sessão está em uso por outro processo",
        "A sessão não tem conversa concluída para retomar",
        "Sessão não pode ser retomada: durable resume: resume requires explicit recovery before using a torn durable session tail",
        "Identificador de sessão inválido",
    ] {
        assert_eq!(
            resume_event(note(refusal), "s1", false),
            Resume::Refused(refusal.into()),
            "{refusal}"
        );
    }
    assert_eq!(
        resume_event(
            UiEvent::RunFailed {
                run_id: None,
                message: "transcrição ilegível".into()
            },
            "s1",
            false
        ),
        Resume::Refused("transcrição ilegível".into())
    );
    assert_eq!(
        resume_event(
            UiEvent::FatalError {
                run_id: None,
                message: "x".into()
            },
            "s1",
            true
        ),
        Resume::Refused("x".into())
    );
    // Outra sessão no lugar da pedida é recusa.
    assert_eq!(
        resume_event(restored("outra"), "s1", false),
        Resume::Refused(SESSION_FORKED.into())
    );
    assert_eq!(
        resume_event(
            UiEvent::SessionSnapshot {
                session_id: SessionId("nova".into()),
                cwd: "/proj".into(),
                skill_names: vec![]
            },
            "s1",
            false
        ),
        Resume::Refused(SESSION_FORKED.into())
    );
    // Os avisos da abertura vão para a conversa; depois de retomada, nada mais é recusa.
    assert_eq!(
        resume_event(note("MCP · falhou: docs. Use /mcp"), "s1", false),
        Resume::Held("MCP · falhou: docs. Use /mcp".into())
    );
    assert_eq!(
        resume_event(note("A sessão está em uso por outro processo"), "s1", true),
        Resume::Held("A sessão está em uso por outro processo".into())
    );
    assert_eq!(
        resume_event(
            UiEvent::RunFailed {
                run_id: None,
                message: "y".into()
            },
            "s1",
            true
        ),
        Resume::Held("y".into())
    );
    assert!(matches!(
        resume_event(UiEvent::JobsChanged { jobs: vec![] }, "s1", false),
        Resume::Other(UiEvent::JobsChanged { .. })
    ));
    assert!(matches!(
        resume_event(note("Job em segundo plano concluído · x"), "s1", false),
        Resume::Other(_)
    ));
    assert!(resume_refused("Sessão não pode ser retomada: x") && !resume_refused("MCP · falhou"));
}

#[test]
fn a_compact_or_a_shell_command_ignores_the_notices_of_the_opening() {
    let note = |m: &str| UiEvent::Notification { message: m.into() };
    let compact = || State {
        compact: true,
        ..State::default()
    };
    // A confirmação da retomada e o aviso do MCP não encerram o /compact.
    let (st, out) = feed_into(
        compact(),
        vec![note(RESUMED), note("MCP · falhou: docs. Use /mcp")],
    );
    assert!(st.end.is_none(), "{out:?}");
    assert_eq!(
        out,
        [AgentEvent::Raw("MCP · falhou: docs. Use /mcp".into())]
    );
    // A resposta dele, sim.
    let (st, out) = feed_into(st, vec![note("Nothing to compact (session too small)")]);
    assert_eq!(st.end, Some(End::Completed));
    assert_eq!(
        out,
        [
            AgentEvent::Raw("Nothing to compact (session too small)".into()),
            AgentEvent::Done {
                summary: String::new(),
                is_error: false
            }
        ]
    );
    // O "!" que não rodou não toma o aviso do MCP como o motivo.
    let (st, _) = feed_into(
        State {
            shell: ShellState {
                pending: Some(3),
                ..ShellState::default()
            },
            ..State::default()
        },
        vec![note("mcp: docs ainda conectando"), note(RESUMED)],
    );
    assert!(st.shell.note.is_none());
    assert!(
        opening_notice("MCP · x")
            && opening_notice("mcp desativado: y")
            && !opening_notice("Already compacted")
            && !opening_notice("mc")
    );
}

#[test]
fn what_went_with_the_message_is_shown_once() {
    let echo = "leia @src/a.rs e @log.txt\n\n[image · tela.png]\n\n[shell · git status]\n[arquivo · src/a.rs · 1,2 KB]\n[arquivo · log.txt · 256,0 KB · truncado]";
    assert_eq!(
        echo_attachments(echo).as_deref(),
        Some(
            "Foi junto com a mensagem:\n• a saída de !git status\n• src/a.rs (1,2 KB)\n• log.txt (256,0 KB: cortado, o modelo recebeu só o começo do arquivo)"
        )
    );
    assert_eq!(echo_attachments("só texto\n[nota minha]"), None);
    assert_eq!(echo_attachments(""), None);
    // Só o eco da mensagem que começou a execução; os seguintes confirmam as em trânsito.
    let mut st = State {
        echo: true,
        ..State::default()
    };
    st.steers.push_back("mais".into());
    let (st, out) = feed_into(
        st,
        vec![
            UiEvent::UserMessageAdded { text: echo.into() },
            UiEvent::UserMessageAdded {
                text: "mais".into(),
            },
        ],
    );
    assert!(!st.echo);
    assert!(
        matches!(&out[0], AgentEvent::Raw(t) if t.starts_with("Foi junto com a mensagem:")),
        "{out:?}"
    );
    assert_eq!(out[1], AgentEvent::Steered("mais".into()));
    let (_, out) = feed_into(
        State {
            echo: true,
            ..State::default()
        },
        vec![UiEvent::UserMessageAdded { text: "oi".into() }],
    );
    assert!(out.is_empty());
}

#[test]
fn a_new_thinking_cycle_is_a_new_block() {
    let delta = |t: &str| UiEvent::ThinkingDelta { text: t.into() };
    let (st, out) = feed(vec![
        delta("vou editar"),
        delta(" o arquivo"),
        UiEvent::ThinkingEnded,
        delta("  "),
        delta("Preciso corrigir"),
        delta(" o JSON"),
    ]);
    assert!(!st.thinking_ended);
    assert_eq!(
        out,
        [
            AgentEvent::ThinkingDelta("vou editar".into()),
            AgentEvent::ThinkingDelta(" o arquivo".into()),
            AgentEvent::Thinking("Preciso corrigir".into()),
            AgentEvent::ThinkingDelta(" o JSON".into())
        ]
    );
}

#[test]
fn finished_jobs_stay_listed_with_how_they_ended_while_the_engine_lives() {
    let mut g = PoolTestGuard::new();
    let done = |id: &str, state: &str, exit| ShellJobInfo {
        exit_code: exit,
        ..job(id, state)
    };
    let mut e = HostEntry {
        tx: Some(channel::<HostMsg>().0),
        cwd: PathBuf::from("/teste-jobs-terminados"),
        session: Some("s-fim".into()),
        ..HostEntry::default()
    };
    let mut list = vec![
        done("job_1", "completed", Some(0)),
        done("job_2", "failed", Some(2)),
        job("job_3", "running"),
    ];
    list.extend((4..30).map(|i| done(&format!("job_{i}"), "cancelled", None)));
    note_jobs(&mut e, &list);
    assert_eq!(e.jobs, 1, "só os que rodam contam");
    assert_eq!(e.job_done.len(), JOB_HISTORY);
    assert_eq!(e.job_done[0].id, "job_29", "o mais recente primeiro");
    assert_eq!(
        job_outcome(&done("a", "failed", Some(2))),
        "falhou · exit 2"
    );
    assert_eq!(job_outcome(&done("a", "completed", Some(0))), "concluído");
    assert_eq!(job_outcome(&done("a", "lost", None)), "perdido");
    // Pela conversa: os que rodam numa lista, os que terminaram em outra.
    note_jobs(
        &mut e,
        &[
            done("job_1", "completed", Some(0)),
            done("job_2", "failed", Some(2)),
            job("job_3", "running"),
        ],
    );
    let id = u64::MAX - 1500;
    g.track_id(id);
    // Com a contagem em dia: sem ela, `jobs` desiste antes de olhar (e o teste só passava
    // quando outro deixava o contador ligado).
    {
        let mut pool = lock(&POOL);
        pool.insert(id, e);
        recount_jobs(&pool);
    }
    let cwd = Path::new("/teste-jobs-terminados");
    assert_eq!(
        jobs(cwd, "s-fim")
            .iter()
            .map(|j| (j.id.as_str(), j.outcome.clone()))
            .collect::<Vec<_>>(),
        [("job_3", None)]
    );
    let finished = finished_jobs(cwd, "s-fim");
    assert_eq!(
        finished
            .iter()
            .map(|j| (j.id.as_str(), j.outcome.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("job_2", Some("falhou · exit 2")),
            ("job_1", Some("concluído"))
        ]
    );
    assert_eq!(finished[0].elapsed_s, 2);
    assert!(finished_jobs(cwd, "outra").is_empty());
    let mut pool = lock(&POOL);
    pool.remove(&id);
    recount_jobs(&pool);
}

#[test]
fn a_login_change_retires_only_the_engines_of_that_provider() {
    let mut g = PoolTestGuard::new();
    let base = u64::MAX - 1600;
    for i in 0..5 {
        g.track_id(base + i);
    }
    let entry = |provider: &str, jobs: usize, idle: bool| {
        let mut r = req(None, Autonomy::Full, "", "");
        r.provider = provider.into();
        HostEntry {
            tx: Some(channel::<HostMsg>().0),
            key: EngineKey::of(&r),
            cwd: PathBuf::from("/teste-login-provedor"),
            idle_since: idle.then(Instant::now),
            jobs,
            ..HostEntry::default()
        }
    };
    {
        let mut pool = lock(&POOL);
        pool.insert(base, entry("opencode-go", 1, true));
        pool.insert(base + 1, entry("opencode-go", 0, true));
        pool.insert(base + 2, entry("anthropic", 1, true));
        pool.insert(base + 3, entry("", 0, true));
        pool.insert(base + 4, entry("anthropic", 1, false));
    }
    retire_idle_engines("opencode-go");
    {
        let pool = lock(&POOL);
        assert!(
            pool[&base].tx.is_some() && pool[&base].stale && pool[&base].relogin,
            "com job: fica, marcado"
        );
        assert!(pool[&(base + 1)].tx.is_none(), "parado e sem job: fecha");
        assert!(
            pool[&(base + 2)].tx.is_some() && !pool[&(base + 2)].stale,
            "outro provedor segue"
        );
        assert!(
            pool[&(base + 3)].tx.is_none(),
            "o que abriu sem provedor fecha"
        );
        // A chave de API trocada: o motor do job não atende mais mensagens; o do OAuth relê o login.
        assert!(keeps_old_key(&pool[&base]));
        let key = pool[&base].key.clone();
        assert!(!serves_prompt(&pool[&base], &key, pool[&base].config));
    }
    retire_idle_engines("anthropic");
    let mut pool = lock(&POOL);
    assert!(
        pool[&(base + 4)].relogin && !keeps_old_key(&pool[&(base + 4)]),
        "login OAuth: o motor segue"
    );
    let e = pool.get_mut(&(base + 4)).unwrap();
    let key = e.key.clone();
    assert!(serves_prompt(e, &key, e.config));
    // Aberto sem login: só um motor novo atende.
    e.no_login = true;
    assert!(!serves_prompt(e, &key, e.config));
    e.no_login = false;
    // O slim.toml mudou: com job rodando o motor fica; sem job, abre outro.
    let other = ConfigStamp([Some((SystemTime::UNIX_EPOCH, 9)), None]);
    assert!(serves_prompt(e, &key, other));
    e.jobs = 0;
    assert!(!serves_prompt(e, &key, other));
    let mut other_key = key.clone();
    other_key.model = "outro".into();
    assert!(!serves_prompt(e, &other_key, e.config));
    drop(pool);
    lock(&POOL).retain(|k, _| *k < base || *k > base + 4);
}

#[test]
fn images_and_project_files_are_attachments_that_wait_for_a_new_reply() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-anexo-steer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("tela.png"), b"png").unwrap();
    std::fs::write(dir.join("src/a.rs"), b"fn main() {}").unwrap();
    assert!(carries_attachments(&dir, "veja @tela.png"));
    assert!(carries_attachments(&dir, "leia @src/a.rs"));
    let outside = std::env::temp_dir().join(format!(
        "slim-desktop-anexo-fora-{}.png",
        std::process::id()
    ));
    std::fs::write(&outside, b"png").unwrap();
    assert!(
        carries_attachments(&dir, &format!("@{}", outside.display())),
        "imagem colada fora do projeto"
    );
    for plain in ["oi", "@todos olhem", "mail@x.png", "@nada.rs"] {
        assert!(!carries_attachments(&dir, plain), "{plain}");
    }
    let _ = std::fs::remove_file(outside);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Provedor de mentira: responde a cada pedido com um texto fixo em SSE e guarda os corpos.
fn fake_provider(stop: Arc<AtomicBool>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let handle = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        while !stop.load(Ordering::Acquire) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            // Curto: a conexão de aquecimento do Slim fica aberta sem pedir nada.
            stream
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                // Conexão aberta só para aquecer (sem pedido) fecha ou cala: ignora.
                match stream.read(&mut chunk) {
                    Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                    _ => break None,
                }
                let text = String::from_utf8_lossy(&buf);
                let Some(head_end) = text.find("\r\n\r\n") else {
                    continue;
                };
                let len = text[..head_end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if buf.len() >= head_end + 4 + len {
                    break Some(String::from_utf8_lossy(&buf[head_end + 4..]).into_owned());
                }
            };
            let Some(body) = body else { continue };
            // "demora" no pedido: o provedor fica calado, para o teste de parada.
            if body.contains("demora") {
                let deadline = Instant::now() + Duration::from_secs(20);
                while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            // "use o quadro": a primeira resposta chama a ferramenta do quadro; depois do
            // resultado dela, o texto de sempre.
            let tool_turn = body.contains("use o quadro") && !body.contains("\"role\":\"tool\"");
            bodies.push(body);
            let payload = if tool_turn {
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"mcp__slim_swarm__board_post\",\"arguments\":\"{\\\"text\\\":\\\"@coordinator feito pelo Slim\\\"}\"}}]}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"
            } else {
                "data: {\"choices\":[{\"delta\":{\"content\":\"Olá do Slim\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n"
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
        }
        bodies
    });
    (endpoint, handle)
}

fn turn(dir: &Path, resume: Option<&str>, prompt: &str) -> Vec<AgentEvent> {
    let mut r = req(resume, Autonomy::ReadOnly, "", prompt);
    r.cwd = dir.to_path_buf();
    run_to_end(r)
}

fn run_to_end(r: RunRequest) -> Vec<AgentEvent> {
    collect(spawn(r))
}

fn collect(handle: RunHandle) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    loop {
        let ev = handle
            .rx
            .recv_timeout(Duration::from_secs(30))
            .expect("o Slim respondeu a tempo");
        let last = matches!(ev, AgentEvent::Exited { .. });
        if ev != AgentEvent::Beat
            && !matches!(ev, AgentEvent::Activity(_) | AgentEvent::Context { .. })
        {
            events.push(ev);
        }
        if last {
            return events;
        }
    }
}

fn session_of(events: &[AgentEvent]) -> String {
    events
        .iter()
        .find_map(|e| {
            if let AgentEvent::SessionId(id) = e {
                Some(id.clone())
            } else {
                None
            }
        })
        .expect("sessão criada")
}

fn board_files() -> usize {
    let prefix = format!("slim-desktop-swarm-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .count()
}

/// Roda em processo próprio, chamado por `native_run_streams_persists_and_resumes`: o Slim lê
/// provedor, chave e configuração do ambiente, que não pode ser trocado com outros testes rodando.
#[test]
#[ignore = "processo filho do teste native_run_streams_persists_and_resumes"]
fn e2e_child() {
    let dir = PathBuf::from(
        std::env::var_os("SLIM_DESKTOP_SLIM_E2E_DIR").expect("chamado pelo teste pai"),
    );
    let first = turn(&dir, None, "primeira pergunta");
    let id = session_of(&first);
    let text: String = first
        .iter()
        .filter_map(|e| {
            if let AgentEvent::TextDelta(t) = e {
                Some(t.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(text, "Olá do Slim", "{first:?}");
    assert!(
        first.contains(&AgentEvent::Done {
            summary: "10 tokens de entrada, 2 de saída".into(),
            is_error: false
        }),
        "{first:?}"
    );
    assert_eq!(
        first.last(),
        Some(&AgentEvent::Exited {
            code: Some(0),
            stderr_tail: String::new()
        })
    );
    assert!(session_path(&dir, &id).unwrap().is_file());
    let started = ENGINES_STARTED.load(Ordering::Relaxed);

    // A segunda mensagem vai para o motor vivo da conversa (nenhum motor novo).
    let second = turn(&dir, Some(&id), "segunda pergunta");
    assert!(
        second.contains(&AgentEvent::SessionId(id.clone())),
        "{second:?}"
    );
    assert!(
        second.iter().any(|e| matches!(
            e,
            AgentEvent::Done {
                is_error: false,
                ..
            }
        )),
        "{second:?}"
    );
    assert_eq!(
        ENGINES_STARTED.load(Ordering::Relaxed),
        started,
        "a segunda mensagem reaproveita o motor"
    );
    // Com outro modelo, o motor antigo fecha e um novo retoma o mesmo arquivo.
    let mut other = req(
        Some(&id),
        Autonomy::Full,
        "modelo-de-teste",
        "terceira pergunta",
    );
    other.cwd = dir.clone();
    let third = run_to_end(other);
    assert!(
        third.iter().any(|e| matches!(
            e,
            AgentEvent::Done {
                is_error: false,
                ..
            }
        )),
        "{third:?}"
    );
    assert_eq!(ENGINES_STARTED.load(Ordering::Relaxed), started + 1);
    assert_eq!(
        lock(&POOL)
            .values()
            .filter(|e| e.session.as_deref() == Some(id.as_str()))
            .count(),
        1,
        "um motor por conversa"
    );

    // O caminho do terminal (PreparePrompt): o `@arquivo` do projeto vai anexado pelo Slim, a
    // imagem vai como imagem e o modo muda antes da mensagem, no mesmo motor.
    std::fs::write(dir.join("notas.txt"), "conteúdo das notas do projeto").unwrap();
    std::fs::write(dir.join("tela.png"), b"\x89PNG-teste").unwrap();
    let on_id = |autonomy, prompt: &str| {
        let mut r = req(Some(&id), autonomy, "modelo-de-teste", prompt);
        r.cwd = dir.clone();
        r
    };
    let done = |events: &[AgentEvent]| {
        events.iter().any(|e| {
            matches!(
                e,
                AgentEvent::Done {
                    is_error: false,
                    ..
                }
            )
        })
    };
    let fourth = run_to_end(on_id(
        Autonomy::ReadOnly,
        "quarta pergunta @notas.txt @tela.png",
    ));
    assert!(done(&fourth), "{fourth:?}");
    assert_eq!(
        ENGINES_STARTED.load(Ordering::Relaxed),
        started + 1,
        "o modo e os anexos não abrem outro motor"
    );
    // O "!" da pessoa roda no shell do projeto (no automático) e a saída vai com a mensagem seguinte.
    let shell = collect(user_shell(
        on_id(Autonomy::Full, ""),
        "echo saida-$((40+2))".into(),
    ));
    assert!(
        shell
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolStart { name, .. } if name == "shell")),
        "{shell:?}"
    );
    assert!(done(&shell), "{shell:?}");
    let fifth = run_to_end(on_id(Autonomy::Full, "quinta pergunta"));
    assert!(done(&fifth), "{fifth:?}");
    // `/compact` com o motor fechado: abre um que retoma a sessão e compacta nele.
    close_engine(&dir, &id);
    let compacted = collect(compact(on_id(Autonomy::Full, ""), String::new()));
    assert!(
        compacted.contains(&AgentEvent::SessionId(id.clone())) && done(&compacted),
        "{compacted:?}"
    );
    // Termina com a resposta do /compact, não com a confirmação da retomada.
    assert!(
            compacted.iter().any(|e| matches!(e, AgentEvent::Raw(t) if t.starts_with("O Slim resumiu") || t == "Nothing to compact (session too small)" || t == "Already compacted")),
            "{compacted:?}"
        );
    assert!(
        !compacted
            .iter()
            .any(|e| matches!(e, AgentEvent::Raw(t) | AgentEvent::Error(t) if t == RESUMED)),
        "{compacted:?}"
    );
    let gone = |sid: &str| {
        let until = Instant::now() + Duration::from_secs(10);
        while lock(&POOL)
            .values()
            .any(|e| e.session.as_deref() == Some(sid))
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        !lock(&POOL)
            .values()
            .any(|e| e.session.as_deref() == Some(sid))
    };
    let wait_for = |what: &dyn Fn() -> bool| {
        let until = Instant::now() + Duration::from_secs(15);
        while !what() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        what()
    };

    // `/mcp` com o motor fechado: abre um que retoma a sessão, e a lista chega como aviso.
    close_engine(&dir, &id);
    assert!(gone(&id), "o motor fechou");
    mcp(on_id(Autonomy::Full, ""), "/mcp").unwrap();
    let listed = || {
        lock(&NOTICES).iter().any(|(cwd, sid, n)| cwd == &dir && sid == &id && matches!(n, Notice::Text { text, is_error: false } if text.starts_with("Nenhum servidor MCP")))
    };
    assert!(
        wait_for(&listed),
        "{:?}",
        lock(&NOTICES)
            .iter()
            .map(|(_, _, n)| format!("{n:?}"))
            .collect::<Vec<_>>()
    );
    // A conversa foi para Planejar com o motor parado; um `!&` dela no automático passa o motor
    // para o automático antes (o Slim só roda comando em segundo plano nele).
    assert!(set_mode(&dir, &id, OperatingMode::Plan));
    background_shell(on_id(Autonomy::Full, ""), "sleep 8".into());
    assert!(
        wait_for(&|| jobs(&dir, &id).len() == 1),
        "o comando em segundo plano rodou: {:?}",
        lock(&NOTICES)
            .iter()
            .map(|(_, _, n)| format!("{n:?}"))
            .collect::<Vec<_>>()
    );
    assert!(running_jobs() >= 1);
    assert_eq!(
        ENGINES_STARTED.load(Ordering::Relaxed),
        started + 3,
        "o `!&` foi para o motor aberto pelo `/mcp`"
    );
    assert!(
        !lock(&NOTICES)
            .iter()
            .any(|(_, _, n)| matches!(n, Notice::Text { text, .. } if text == RESUMED)),
        "a confirmação da retomada não vira aviso"
    );

    // A sessão ficou com o fim cortado (o app fechou no meio de uma gravação): o Slim não
    // retoma sem o `--recover`; a conversa recebe o pedido e, recuperada, continua.
    close_engine(&dir, &id);
    assert!(gone(&id), "o motor fechou");
    let file = session_path(&dir, &id).unwrap();
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        f.write_all(br#"{"type":"entry","seq":"#).unwrap();
    }
    // Um /compact com o motor fechado não segue numa sessão nova: recusa, pede a recuperação e fecha.
    let torn_compact = collect(compact(on_id(Autonomy::Full, ""), String::new()));
    assert!(
        torn_compact.contains(&AgentEvent::NeedsRecovery(Recovery::Repair)),
        "{torn_compact:?}"
    );
    assert!(
        torn_compact.iter().any(
            |e| matches!(e, AgentEvent::Error(m) if m.starts_with("O Slim não retomou a sessão"))
        ),
        "{torn_compact:?}"
    );
    assert!(
        !done(&torn_compact)
            && !torn_compact
                .iter()
                .any(|e| matches!(e, AgentEvent::SessionId(s) if s != &id)),
        "{torn_compact:?}"
    );
    assert!(gone(&id), "o motor da retomada recusada fechou");
    let torn = turn(&dir, Some(&id), "sexta pergunta");
    assert!(
        torn.contains(&AgentEvent::NeedsRecovery(Recovery::Repair)),
        "{torn:?}"
    );
    assert!(
        torn.iter().any(
            |e| matches!(e, AgentEvent::Error(m) if recovery_needed(m) == Some(Recovery::Repair))
        ),
        "{torn:?}"
    );
    recover_session(&dir, &id, false).unwrap();
    assert!(
        slim_core::session::preflight_session(&file)
            .unwrap()
            .can_resume_v2()
    );
    let healed = turn(&dir, Some(&id), "sexta pergunta");
    assert!(
        done(&healed)
            && !healed
                .iter()
                .any(|e| matches!(e, AgentEvent::NeedsRecovery(_))),
        "{healed:?}"
    );

    // Agente de swarm (só leitura, como um verificador): o Slim recebe o servidor do quadro
    // de verdade só neste motor, roda no automático e a ferramenta chega ao quadro.
    let swarm = dir.join("swarm");
    std::fs::create_dir_all(&swarm).unwrap();
    let add = |n: u64, name: &str, role: &str| {
        serde_json::json!({"n": n, "from": "app", "at_ms": 1, "kind": "control", "control": {"op": "add", "member": {"name": name, "role": role, "created_by": "app"}}}).to_string()
    };
    std::fs::write(
        swarm.join("board.jsonl"),
        format!(
            "{}\n{}\n",
            add(1, "coordinator", "coordinator"),
            add(2, "backend", "worker")
        ),
    )
    .unwrap();
    let exe = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut r = req(None, Autonomy::ReadOnly, "", "use o quadro");
    r.cwd = dir.clone();
    r.swarm = Some(SwarmRun {
        system_prompt: "Your name on the board is @backend.".into(),
        ..board(
            &exe,
            &[
                "slim::tests::board_server_child",
                "--exact",
                "--ignored",
                "--nocapture",
                "-q",
                &swarm.to_string_lossy(),
                "backend",
            ],
        )
    });
    let events = run_to_end(r);
    let tool_end = events.iter().find_map(|e| {
        if let AgentEvent::ToolEnd {
            output, is_error, ..
        } = e
        {
            Some((output.clone(), *is_error))
        } else {
            None
        }
    });
    assert!(
        matches!(&tool_end, Some((out, false)) if out.contains("Posted #3")),
        "{events:?}"
    );
    assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolStart { name, .. } if name == "mcp__slim_swarm__board_post")), "{events:?}");
    let last = std::fs::read_to_string(swarm.join("board.jsonl"))
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_string();
    let last: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(
        (last["from"].as_str(), last["text"].as_str()),
        (Some("backend"), Some("@coordinator feito pelo Slim")),
        "{last}"
    );
    // MCP roda 100% in-process sem escrever arquivos --mcp-config temporários no disco.
    assert_eq!(board_files(), 0, "MCP do swarm não cria arquivo temporário");
    let member = session_of(&events);
    close_engine(&dir, &member);

    // Parar no meio: o Slim cancela o turno e a conversa registra a interrupção.
    let mut slow = req(None, Autonomy::ReadOnly, "", "demora");
    slow.cwd = dir.clone();
    let handle = spawn(slow);
    let wait = |h: &RunHandle| {
        h.rx.recv_timeout(Duration::from_secs(30))
            .expect("o Slim respondeu a tempo")
    };
    while wait(&handle) != AgentEvent::Beat {}
    let asked = Instant::now();
    handle.stop();
    let end = loop {
        let ev = wait(&handle);
        if matches!(ev, AgentEvent::Exited { .. }) {
            break ev;
        }
    };
    assert_eq!(
        end,
        AgentEvent::Exited {
            code: None,
            stderr_tail: String::new()
        }
    );
    assert!(
        asked.elapsed() < STOP_GRACE + Duration::from_secs(2),
        "parou em {:?}",
        asked.elapsed()
    );

    let missing = turn(&dir, Some("nao-existe"), "x");
    assert!(
        matches!(&missing[0], AgentEvent::Error(m) if m.starts_with("O Slim não iniciou")),
        "{missing:?}"
    );
    assert_eq!(missing.len(), 2);

    // Fechar o app fecha todos os motores que sobraram.
    assert!(!lock(&POOL).is_empty());
    shutdown_engines(Instant::now() + Duration::from_secs(10));
    assert!(lock(&POOL).is_empty(), "todos os motores fecharam");
}

/// O servidor do quadro de verdade, chamado pelo Slim no teste acima: este binário de teste
/// faz o papel do `slim-desktop --swarm-mcp <pasta> <agente>` (a pasta e o agente vêm por último
/// na linha de comando; as linhas que o executor de testes escreve o Slim ignora).
#[test]
#[ignore = "servidor MCP do teste native_run_streams_persists_and_resumes"]
fn board_server_child() {
    let args: Vec<String> = std::env::args().collect();
    let [.., dir, member] = args.as_slice() else {
        panic!("chamado pelo Slim")
    };
    let mut tools = crate::swarm::tools::MemberTools::open(PathBuf::from(dir), member);
    crate::swarm::mcp::serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        &mut tools,
    )
    .unwrap();
}

#[test]
fn native_run_streams_persists_and_resumes() {
    let dir = std::env::temp_dir().join(format!("slim-desktop-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let work = dir.join("projeto");
    std::fs::create_dir_all(&work).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (endpoint, server) = fake_provider(stop.clone());
    // Nada do Slim de verdade entra: pasta pessoal, login e configuração apontam para a pasta de teste.
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "slim::tests::e2e_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("SLIM_DESKTOP_SLIM_E2E_DIR", work.canonicalize().unwrap())
        .env("HOME", &dir)
        .env("SLIM_AUTH_FILE", dir.join("auth.json"))
        .env("SLIM_CONFIG_FILE", dir.join("slim.toml"))
        .env("SLIM_PROVIDER", "openai-compatible")
        .env("SLIM_ENDPOINT", &endpoint)
        .env("SLIM_API_KEY", "chave-de-teste")
        .env("SLIM_MODEL", "modelo-de-teste")
        .env("SLIM_CONTEXT_WINDOW_TOKENS", "100000")
        .output()
        .unwrap();
    stop.store(true, Ordering::Release);
    let bodies = server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let resumed = bodies
        .iter()
        .find(|b| b.contains("segunda pergunta"))
        .expect("segundo pedido chegou ao provedor");
    assert!(
        resumed.contains("primeira pergunta") && resumed.contains("Olá do Slim"),
        "o motor vivo levou o histórico: {resumed}"
    );
    let reopened = bodies
        .iter()
        .find(|b| b.contains("terceira pergunta"))
        .expect("terceiro pedido chegou ao provedor");
    assert!(
        reopened.contains("primeira pergunta") && reopened.contains("segunda pergunta"),
        "o motor novo retomou o arquivo da sessão: {reopened}"
    );
    let attached = bodies
        .iter()
        .find(|b| b.contains("quarta pergunta"))
        .expect("quarto pedido chegou ao provedor");
    assert!(
        attached.contains("conteúdo das notas do projeto"),
        "o Slim anexou o arquivo do projeto: {attached}"
    );
    assert!(
        attached.contains("data:image/png;base64,") && attached.contains("[imagem: tela.png]"),
        "a imagem foi como imagem: {attached}"
    );
    let after_shell = bodies
        .iter()
        .find(|b| b.contains("quinta pergunta"))
        .expect("quinto pedido chegou ao provedor");
    assert!(
        after_shell.contains("saida-42"),
        "a saída do ! foi com a mensagem seguinte: {after_shell}"
    );
    let healed = bodies
        .iter()
        .find(|b| b.contains("sexta pergunta"))
        .expect("a sessão recuperada chegou ao provedor");
    assert!(
        healed.contains("Olá do Slim"),
        "a recuperação manteve a conversa: {healed}"
    );
}

#[test]
fn job_completed_toasts_are_omitted_and_thinking_started_updates_activity() {
    assert!(is_job_completed_toast("shell-4 · concluído · 751ms"));
    assert!(!is_job_completed_toast("shell-4 · falhou · exit 2 · 420ms"));
    assert!(!is_job_completed_toast("Outro aviso normal"));

    let mut st = State::default();
    let mut out = Vec::new();
    project(
        UiEvent::Notification {
            message: "shell-4 · concluído · 751ms".into(),
        },
        &mut st,
        &mut out,
    );
    assert!(
        out.is_empty(),
        "aviso repetitivo de shell concluído não entra na conversa: {out:?}"
    );
    project(UiEvent::ThinkingStarted, &mut st, &mut out);
    assert!(out.contains(&AgentEvent::Activity("Pensando".into())));
}

#[test]
fn done_signal_wakes_immediately_without_polling() {
    let sig = DoneSignal::new();
    let tx = sig.clone();
    let t0 = Instant::now();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(10));
        tx.mark_done();
    });
    assert!(sig.wait_timeout(Duration::from_secs(2)));
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "levou {:?}",
        t0.elapsed()
    );
    assert!(sig.is_done());
    h.join().unwrap();
}

#[test]
fn coalesce_deltas_merges_adjacent_deltas_and_preserves_event_order() {
    let mut out = vec![
        AgentEvent::TextDelta("Olá ".into()),
        AgentEvent::TextDelta("mundo".into()),
        AgentEvent::Beat,
        AgentEvent::ThinkingDelta("a".into()),
        AgentEvent::ThinkingDelta("b".into()),
        AgentEvent::ToolStart {
            id: "1".into(),
            name: "read".into(),
            input: "x".into(),
        },
        AgentEvent::TextDelta("fim".into()),
    ];
    coalesce_deltas(&mut out);
    assert_eq!(
        out,
        vec![
            AgentEvent::TextDelta("Olá mundo".into()),
            AgentEvent::Beat,
            AgentEvent::ThinkingDelta("ab".into()),
            AgentEvent::ToolStart {
                id: "1".into(),
                name: "read".into(),
                input: "x".into()
            },
            AgentEvent::TextDelta("fim".into()),
        ]
    );
}

#[test]
fn live_model_command_covers_all_providers_including_anthropic_and_defaults() {
    use slim_core::provider as sp;
    assert!(matches!(
        live_model_command("anthropic", "claude-sonnet-4-6", "high"),
        Some(UiCommand::SetAnthropicModel { .. })
    ));
    assert!(matches!(
        live_model_command("anthropic", "", "high"),
        Some(UiCommand::SetAnthropicModel { .. })
    ));
    assert!(matches!(
        live_model_command("openai-codex", "gpt-5.6-luna", "high"),
        Some(UiCommand::SetModel { .. })
    ));
    assert!(matches!(
        live_model_command("openai-codex", "", "high"),
        Some(UiCommand::SetModel { .. })
    ));
    assert!(matches!(
        live_model_command("opencode-go", sp::OPENCODE_GO_DEFAULT_MODEL, ""),
        Some(UiCommand::SetOpenCodeModel { .. })
    ));
    assert!(matches!(
        live_model_command("opencode-zen", sp::OPENCODE_ZEN_DEFAULT_MODEL, ""),
        Some(UiCommand::SetZenModel { .. })
    ));
    assert!(matches!(
        live_model_command("clinepass", sp::CLINEPASS_DEFAULT_MODEL, ""),
        Some(UiCommand::SetClinePassModel { .. })
    ));
    assert!(matches!(
        live_model_command("command-code", sp::COMMANDCODE_DEFAULT_MODEL, ""),
        Some(UiCommand::SetCommandCodeModel { .. })
    ));
    assert!(matches!(
        live_model_command("xai", sp::XAI_DEFAULT_MODEL, ""),
        Some(UiCommand::SetXaiModel { .. })
    ));
    assert!(matches!(
        live_model_command("open-design", sp::OPEN_DESIGN_DEFAULT_MODEL, ""),
        Some(UiCommand::SetOpenDesignModel { .. })
    ));
    assert!(matches!(
        live_model_command("devin", sp::DEVIN_DEFAULT_MODEL, ""),
        Some(UiCommand::SetDevinModel { effort: None, .. })
    ));
    assert!(live_model_command("anthropic", "claude-opus-4-6", "off").is_none());
    assert!(live_model_command("", "gpt-5.6-luna", "high").is_none());
}


#[test]
fn devin_effort_validation_uses_catalog_routes() {
    let entry = slim_core::provider::DevinCatalogEntry {
        id: "swe-2".into(),
        effort_routes: vec![
            ("medium".into(), "swe-2-medium".into()),
            ("high".into(), "swe-2-high".into()),
        ],
        ..Default::default()
    };
    assert!(devin_effort_supported(Some(&entry), slim_tui::api::ReasoningEffort::High));
    assert!(!devin_effort_supported(Some(&entry), slim_tui::api::ReasoningEffort::Ultra));
    assert!(devin_effort_supported(None, slim_tui::api::ReasoningEffort::Ultra));
}

#[test]
fn can_live_switch_model_allows_cross_provider_anthropic_and_thinking_toggle() {
    let cfg = ConfigStamp::default();
    let entry = HostEntry {
        key: EngineKey {
            provider: "anthropic".into(),
            model: "claude-opus-4-7".into(),
            effort: "high".into(),
            board: None,
            thinking: true,
            anthropic_fast: false,
        },
        config: cfg,
        ..HostEntry::default()
    };
    let to_codex = EngineKey {
        provider: "openai-codex".into(),
        model: "gpt-5.6-luna".into(),
        effort: "high".into(),
        board: None,
        thinking: true,
        anthropic_fast: false,
    };
    let to_anthropic_low = EngineKey {
        provider: "anthropic".into(),
        model: "claude-opus-4-7".into(),
        effort: "low".into(),
        board: None,
        thinking: false,
        anthropic_fast: false,
    };
    let to_anthropic_fast = EngineKey {
        anthropic_fast: true,
        ..entry.key.clone()
    };
    assert!(can_live_switch_model(&entry, &to_codex, cfg));
    assert!(can_live_switch_model(&entry, &to_anthropic_low, cfg));
    assert!(can_live_switch_model(&entry, &to_anthropic_fast, cfg));
}

#[test]
fn jobs_snapshot_returns_empty_fast_when_no_jobs_present() {
    let (running, done) = jobs_snapshot(Path::new("/nao-existe-snapshot"), "sessao-inexistente");
    assert!(running.is_empty() && done.is_empty());
}

#[test]
fn done_summary_and_compaction_notice_surface_cache_and_token_deltas() {
    let mut st = State {
        usage: UsageState {
            tokens: (100_000, 2_000),
            cache_read: 85_000,
            ..UsageState::default()
        },
        ..State::default()
    };
    assert_eq!(
        done_summary(&st),
        "100.000 tokens de entrada, 2.000 de saída · 85% cache"
    );
    let mut out = Vec::new();
    project(
        UiEvent::CompactionState {
            state: slim_core::context::CompactionStatus::Applied,
            reason: slim_core::context::CompactionReason::Threshold,
            tokens_before: 184_000,
            tokens_after: 22_000,
            duration_ms: 1_800,
        },
        &mut st,
        &mut out,
    );
    project(UiEvent::CompactionCompleted, &mut st, &mut out);
    assert_eq!(
        out,
        vec![AgentEvent::Raw(
            "O Slim resumiu a conversa para caber no contexto (184.000 → 22.000 tokens · 1.8s)."
                .into()
        )]
    );
    let mut filtered_out = Vec::new();
    project(
        UiEvent::RunStopped {
            run_id: 1,
            message: "Provider safety filter refused to respond to this conversation context."
                .into(),
        },
        &mut st,
        &mut filtered_out,
    );
    assert!(matches!(
        filtered_out.as_slice(),
        [AgentEvent::Error(msg)] if msg.contains("filtro de segurança deste modelo")
    ));
}

#[test]
fn fast_speculative_compaction_reports_instant_notice() {
    let mut st = State::default();
    let mut out = Vec::new();
    project(
        UiEvent::CompactionState {
            state: slim_core::context::CompactionStatus::Applied,
            reason: slim_core::context::CompactionReason::Manual,
            tokens_before: 184_000,
            tokens_after: 22_000,
            duration_ms: 4,
        },
        &mut st,
        &mut out,
    );
    project(UiEvent::CompactionCompleted, &mut st, &mut out);
    assert_eq!(
        out,
        vec![AgentEvent::Raw(
            "O Slim resumiu a conversa instantaneamente (184.000 → 22.000 tokens).".into()
        )]
    );
}

#[test]
fn anthropic_fast_mode_flag_and_live_switch_work_cleanly() {
    let mut r = req(None, Autonomy::Full, "claude-opus-5-5", "oi");
    r.provider = "anthropic".into();
    assert!(!build_args(&r, None).unwrap().contains(&"--anthropic-fast".to_string()));
    r.anthropic_fast = true;
    assert!(build_args(&r, None).unwrap().contains(&"--anthropic-fast".to_string()));

    let mut d = req(None, Autonomy::Full, "swe-2", "oi");
    d.provider = "devin".into();
    d.anthropic_fast = true;
    assert!(!build_args(&d, None).unwrap().contains(&"--anthropic-fast".to_string()));
}

#[test]
fn maybe_keep_alive_skips_4m_ping_for_anthropic_1h_prefix() {
    let mut g = PoolTestGuard::new();
    let cwd = PathBuf::from("/tmp/slim-test-ka-anthropic-1h");
    let sid_ant = "ka-ant-1h-sess";
    let sid_dev = "ka-dev-5m-sess";
    g.track_ctx(cwd.clone(), sid_ant.into());
    g.track_ctx(cwd.clone(), sid_dev.into());
    let (tx_ant, _rx_ant) = std::sync::mpsc::channel::<HostMsg>();
    let (cmd_tx_ant, cmd_rx_ant) = std::sync::mpsc::channel::<UiCommand>();
    let (tx_dev, _rx_dev) = std::sync::mpsc::channel::<HostMsg>();
    let (cmd_tx_dev, cmd_rx_dev) = std::sync::mpsc::channel::<UiCommand>();

    let now = Instant::now();
    let old = now - Duration::from_secs(260);
    {
        let mut ctx = lock(&LIVE_CONTEXT);
        ctx.insert(
            (cwd.clone(), sid_ant.into()),
            ContextTelemetry {
                cache_read_tokens: 40_000,
                last_cache_read_tokens: 40_000,
                ..ContextTelemetry::default()
            },
        );
        ctx.insert(
            (cwd.clone(), sid_dev.into()),
            ContextTelemetry {
                cache_read_tokens: 40_000,
                last_cache_read_tokens: 40_000,
                ..ContextTelemetry::default()
            },
        );
    }
    let id_ant = 9_990_001;
    let id_dev = 9_990_002;
    g.track_id(id_ant);
    g.track_id(id_dev);
    {
        let mut pool = lock(&POOL);
        pool.insert(
            id_ant,
            HostEntry {
                tx: Some(tx_ant),
                commands: Some(cmd_tx_ant),
                key: EngineKey {
                    provider: "anthropic".into(),
                    ..EngineKey::default()
                },
                cwd: cwd.clone(),
                session: Some(sid_ant.into()),
                idle_since: Some(old),
                last_provider_activity: Some(old),
                ..HostEntry::default()
            },
        );
        pool.insert(
            id_dev,
            HostEntry {
                tx: Some(tx_dev),
                commands: Some(cmd_tx_dev),
                key: EngineKey {
                    provider: "devin".into(),
                    ..EngineKey::default()
                },
                cwd: cwd.clone(),
                session: Some(sid_dev.into()),
                idle_since: Some(old),
                last_provider_activity: Some(old),
                ..HostEntry::default()
            },
        );
    }

    assert!(
        maybe_keep_alive(&cwd, sid_ant, true, false).is_none(),
        "Anthropic >= 8k tokens already uses 1h TTL and must not send a 4m keep-alive ping"
    );
    assert!(cmd_rx_ant.try_recv().is_err());

    assert!(
        maybe_keep_alive(&cwd, sid_dev, true, false).is_some(),
        "Devin (5m TTL) must still trigger keep-alive in the 4m..5m window"
    );
    assert!(matches!(cmd_rx_dev.try_recv(), Ok(UiCommand::CacheKeepAlive)));

    // Clean up static test entries
    let mut pool = lock(&POOL);
    pool.remove(&id_ant);
    pool.remove(&id_dev);
    let mut ctx = lock(&LIVE_CONTEXT);
    ctx.remove(&(cwd.clone(), sid_ant.into()));
    ctx.remove(&(cwd, sid_dev.into()));
}

#[test]
fn live_model_switch_preserves_subagents_and_syncs_anthropic_fast() {
    let base_key = EngineKey {
        provider: "anthropic".into(),
        model: "claude-opus-4-6".into(),
        effort: "medium".into(),
        thinking: true,
        anthropic_fast: false,
        ..EngineKey::default()
    };
    let fast_key = EngineKey {
        anthropic_fast: true,
        ..base_key.clone()
    };
    let stamp = ConfigStamp::default();
    let stale_with_subagents = HostEntry {
        tx: Some(channel::<HostMsg>().0),
        key: base_key.clone(),
        config: stamp,
        stale: true,
        subagents: 1,
        ..HostEntry::default()
    };
    assert!(
        can_live_switch_model(&stale_with_subagents, &fast_key, stamp),
        "active subagents must allow live switch instead of tearing down the engine"
    );

    // Syncing `anthropic_fast` in POOL must make `serves_prompt` true on the following prompt.
    let mut live_entry = HostEntry {
        tx: Some(channel::<HostMsg>().0),
        key: base_key,
        config: stamp,
        ..HostEntry::default()
    };
    assert!(!serves_prompt(&live_entry, &fast_key, stamp));
    assert!(can_live_switch_model(&live_entry, &fast_key, stamp));
    live_entry.key.anthropic_fast = fast_key.anthropic_fast;
    assert!(serves_prompt(&live_entry, &fast_key, stamp));
}

#[test]
fn page_push_preserves_order_when_utf8_crosses_half() {
    // max = 10 -> half = 5. Empurra 4 bytes ASCII + "é" (2 bytes, cruza half=5),
    // depois empurra outro chunk de 1 byte "z": o chunk seguinte nunca pode voltar para `head`.
    let mut p = Page {
        max: 10,
        ..Page::default()
    };
    p.push("abcdé");
    p.push("z");
    p.push("0123456789");
    let rendered = p.text();
    assert!(
        rendered.starts_with("abcd\n"),
        "head não deve receber bytes fora de ordem após o tail iniciar: {rendered:?}"
    );
    assert!(rendered.ends_with("56789"), "tail deve preservar o fim: {rendered:?}");
}

#[test]
fn context_telemetry_prefix_tokens_uses_latest_not_cumulative() {
    let mut ct = ContextTelemetry::default();
    apply_context_update(
        &mut ct,
        ContextUpdate::Usage {
            uncached_input_tokens: 1_000,
            cache_read_tokens: 12_000,
            cache_write_tokens: 2_000,
            output_tokens: 500,
        },
    );
    assert_eq!(ct.prefix_tokens(), 12_000);

    // Segunda requisição no mesmo turno: cumulativo vai a 26_000, mas prefix_tokens usa só o último.
    apply_context_update(
        &mut ct,
        ContextUpdate::Usage {
            uncached_input_tokens: 800,
            cache_read_tokens: 14_000,
            cache_write_tokens: 500,
            output_tokens: 400,
        },
    );
    assert_eq!(ct.cache_read_tokens, 26_000);
    assert_eq!(ct.prefix_tokens(), 14_000);
}

#[test]
fn session_lookup_does_not_leak_empty_session_to_named_session() {
    let cwd = PathBuf::from("/teste-no-leak-empty-session-lookup");
    {
        let mut ctx = lock(&LIVE_CONTEXT);
        ctx.insert(
            (cwd.clone(), String::new()),
            ContextTelemetry {
                system_bytes: 9_999,
                ..ContextTelemetry::default()
            },
        );
    }
    assert!(
        context_telemetry_snapshot(&cwd, "sessao-nomeada").is_none(),
        "sessão nomeada não pode herdar telemetria da chave vazia"
    );
    assert_eq!(
        context_telemetry_snapshot(&cwd, "").map(|c| c.system_bytes),
        Some(9_999)
    );
    lock(&LIVE_CONTEXT).remove(&(cwd, String::new()));
}

#[test]
fn cancelled_drops_deferred_completion_and_reset_for_prompt_clears_stale_flags() {
    let mut st = State::default();
    st.tools.pages.insert(
        1,
        Page {
            call: "call-1".into(),
            ..Page::default()
        },
    );
    st.tools.held.insert("call-1".into(), ("read".into(), true));
    let mut out = Vec::new();
    // RunCompleted fica adiado aguardando página de ferramenta.
    project(UiEvent::RunCompleted { run_id: 41 }, &mut st, &mut out);
    assert!(st.tools.deferred.is_some());
    assert!(st.end.is_none());

    // RunCancelled na fila de controle não pode projetar o RunCompleted adiado nem sobrescrever ended_run_id.
    project(UiEvent::RunCancelled { run_id: 42 }, &mut st, &mut out);
    assert_eq!(st.end, Some(End::Cancelled));
    assert_eq!(st.ended_run_id, Some(42));
    assert!(st.tools.deferred.is_none());
    assert!(
        !out.iter().any(|e| matches!(e, AgentEvent::Done { .. })),
        "RunCancelled não deve emitir Done de um RunCompleted adiado"
    );

    // reset_for_prompt deve zerar compact, ended_run_id, ended_admission e estado de shell.
    st.compact = true;
    st.ended_admission = Some(admission(7));
    st.shell.ran = true;
    st.shell.note = Some("nota".into());
    reset_for_prompt(&mut st);
    assert!(!st.compact);
    assert_eq!(st.ended_run_id, None);
    assert_eq!(st.ended_admission, None);
    assert!(!st.shell.ran);
    assert!(st.shell.note.is_none());
}

#[test]
fn try_mark_idle_refuses_when_message_pending_or_tx_closed() {
    let mut g = PoolTestGuard::new();
    let id = u64::MAX - 9001;
    g.track_id(id);
    let now = Instant::now();
    let (tx, _rx) = channel::<HostMsg>();
    {
        let mut pool = lock(&POOL);
        pool.insert(
            id,
            HostEntry {
                tx: Some(tx),
                cwd: PathBuf::from("/teste-try-mark-idle"),
                ..HostEntry::default()
            },
        );
    }
    // Com mensagem pendente na caixa, não pode marcar ocioso nem arriscar evicção.
    assert!(!try_mark_idle(id, now, || true));
    assert!(
        lock(&POOL).get(&id).unwrap().idle_since.is_none(),
        "idle_since deve permanecer None quando há mensagem pendente"
    );
    // Com `tx == None` (motor já fechado), também recusa marcar ocioso.
    lock(&POOL).get_mut(&id).unwrap().tx = None;
    assert!(!try_mark_idle(id, now, || false));
    assert!(lock(&POOL).get(&id).unwrap().idle_since.is_none());
    lock(&POOL).remove(&id);
}

#[test]
fn host_drive_discards_overtaken_run_started_and_preserves_next_run() {
    let id = u64::MAX - 9002;
    let mut rig = Host::fake_for_test(id, PathBuf::from("/teste-overtaken"), Some("s1".into()));
    let (handle, sub) = pair();
    let mut run = Run::new(sub, State::default());

    // RunCancelled(1) na fila de controle ultrapassa RunStarted(1) na fila de dados;
    // logo depois na fila de dados já vem RunStarted(2) de uma execução seguinte.
    rig.ctrl_tx.send(UiEvent::RunCancelled { run_id: 1 }).unwrap();
    rig.data_tx.send(UiEvent::run_started(1)).unwrap();
    rig.data_tx.send(UiEvent::run_started(2)).unwrap();

    let next = rig.host.drive_for_test(&mut run);
    assert!(matches!(next, Next::Idle));
    // RunStarted(1) foi descartado e RunStarted(2) foi preservado no peek_data.
    assert!(
        matches!(rig.host.peek_data_for_test(), Some(UiEvent::RunStarted { run_id: 2, .. })),
        "RunStarted(1) deve ser descartado e RunStarted(2) preservado"
    );
    let events: Vec<_> = handle.rx.try_iter().collect();
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Exited { code: None, .. })));
}

#[test]
fn host_drive_pauses_events_data_while_deferred_and_handles_cancel_and_disconnect() {
    // 1) Cancelar enquanto `deferred` está pendente conclui localmente sem mandar `CancelRun`
    //    (que cancelaria uma execução autônoma seguinte já iniciada no Slim).
    let id1 = u64::MAX - 9003;
    let mut rig = Host::fake_for_test(id1, PathBuf::from("/teste-deferred-cancel"), Some("s1".into()));
    let (handle, sub) = pair();
    let mut st = State {
        running: true,
        ..State::default()
    };
    st.tools.pages.insert(
        1,
        Page {
            call: "c1".into(),
            ..Page::default()
        },
    );
    st.tools.held.insert("c1".into(), ("read".into(), true));
    let mut run = Run::new(sub, st);
    // Envia um TextDelta antes do RunCompleted para sincronizar o cancelamento sem `sleep`.
    rig.data_tx
        .send(UiEvent::AssistantDelta { text: "ok".into() })
        .unwrap();
    rig.data_tx.send(UiEvent::RunCompleted { run_id: 10 }).unwrap();
    rig.data_tx.send(UiEvent::run_started(11)).unwrap();

    let cancel_thread = std::thread::spawn(move || {
        // Só dispara `stop()` depois de `drive` processar a fila até o `RunCompleted(10)` adiado.
        let _ = handle.rx.recv_timeout(Duration::from_secs(2));
        handle.stop();
        handle
    });
    let next = rig.host.drive_for_test(&mut run);
    let handle = cancel_thread.join().unwrap();
    assert!(matches!(next, Next::Idle));
    assert!(
        !rig.cmds_rx
            .try_iter()
            .any(|c| matches!(c, UiCommand::CancelRun)),
        "cancelar durante espera de página não pode mandar CancelRun para a próxima execução"
    );
    assert!(
        matches!(rig.host.peek_data_for_test(), Some(UiEvent::RunStarted { run_id: 11, .. })),
        "RunStarted(11) da execução autônoma seguinte deve permanecer intacto"
    );
    let _ = handle.rx.try_iter().count();

    // 2) Desconexão (`dead`) com RunCompleted adiado libera prévias e conclui sem falha sintética.
    let id2 = u64::MAX - 9004;
    let mut rig2 = Host::fake_for_test(id2, PathBuf::from("/teste-deferred-dead"), Some("s2".into()));
    let (handle2, sub2) = pair();
    let mut st2 = State {
        running: true,
        ..State::default()
    };
    st2.tools.pages.insert(
        1,
        Page {
            call: "c2".into(),
            ..Page::default()
        },
    );
    st2.tools.outputs.insert("c2".into(), "previa ok".into());
    st2.tools.held.insert("c2".into(), ("read".into(), true));
    let mut run2 = Run::new(sub2, st2);
    rig2.data_tx.send(UiEvent::RunCompleted { run_id: 20 }).unwrap();
    drop(rig2.ctrl_tx);
    drop(rig2.data_tx);

    let next2 = rig2.host.drive_for_test(&mut run2);
    assert!(matches!(next2, Next::Close));
    let evs2: Vec<_> = handle2.rx.try_iter().collect();
    assert!(
        evs2.iter()
            .any(|e| matches!(e, AgentEvent::ToolEnd { id, output, .. } if id == "c2" && output == "previa ok")),
        "prévia da ferramenta retida deve ser emitida na desconexão"
    );
    assert!(evs2.iter().any(|e| matches!(e, AgentEvent::Done { is_error: false, .. })));
    assert!(
        !evs2.iter().any(|e| matches!(e, AgentEvent::Error(_))),
        "execução já concluída não deve virar falha sintética"
    );
}

#[test]
fn host_drive_stop_grace_detaches_and_blocks_join_and_headless_after() {
    let id = u64::MAX - 9005;
    let mut rig = Host::fake_for_test(id, PathBuf::from("/teste-stop-grace"), Some("s1".into()));
    let (h1, sub1) = pair();
    let st = State {
        running: true,
        ..State::default()
    };
    let mut run = Run::new(sub1, st);
    // Simula cancelamento cujo `STOP_GRACE` já venceu com `run.after` pendente (queued = false).
    run.after = Some(req(None, Autonomy::Full, "", "cancelado-nao-rodar"));
    run.queued = false;
    run.cancel_at = Some(Instant::now() - STOP_GRACE - Duration::from_millis(50));

    let msgs_tx = rig.msgs_tx.clone();
    let data_tx = rig.data_tx.clone();
    let wake = rig.wake.clone();
    let driver = std::thread::spawn(move || {
        // Espera `STOP_GRACE` desconectar `sub1`.
        let mut saw_exit = false;
        while let Ok(ev) = h1.rx.recv_timeout(Duration::from_secs(2)) {
            if matches!(ev, AgentEvent::Exited { code: None, .. }) {
                saw_exit = true;
                break;
            }
        }
        assert!(saw_exit, "STOP_GRACE deve desconectar sub1");
        // Envia novo prompt P2 e encerra a execução 1: P2 não pode se juntar nem `after` rodar.
        let (h2, sub2) = pair();
        msgs_tx
            .send(HostMsg::Prompt {
                req: req(None, Autonomy::Full, "", "prompt-novo"),
                sub: sub2,
            })
            .unwrap();
        data_tx.send(UiEvent::RunCompleted { run_id: 1 }).unwrap();
        wake.notify();
        h2
    });

    let next = rig.host.drive_for_test(&mut run);
    let _h2 = driver.join().unwrap();
    assert!(matches!(next, Next::Idle));
    assert!(run.detached, "STOP_GRACE deve marcar run.detached");
    assert!(run.after.is_none(), "run.after cancelado deve ser descartado");
    assert_eq!(
        rig.host.pending_len_for_test(),
        1,
        "novo prompt após STOP_GRACE deve ir para pending, não dar join"
    );
    assert!(
        !rig.cmds_rx
            .try_iter()
            .any(|c| matches!(c, UiCommand::PreparePrompt { .. })),
        "prompt cancelado em run.after nunca pode ser enviado ao Slim"
    );
}

#[test]
fn reload_live_mcp_falls_back_when_first_engine_channel_closed() {
    let mut g = PoolTestGuard::new();
    let cwd = PathBuf::from("/teste-mcp-fallback-dir");
    let canonical = std::fs::canonicalize(&cwd).unwrap_or_else(|_| cwd.clone());
    let id1 = u64::MAX - 9006;
    let id2 = u64::MAX - 9007;
    g.track_id(id1);
    g.track_id(id2);
    let (dead_cmd_tx, dead_cmd_rx) = channel::<UiCommand>();
    drop(dead_cmd_rx);
    let (live_cmd_tx, live_cmd_rx) = channel::<UiCommand>();
    {
        let mut pool = lock(&POOL);
        pool.insert(
            id1,
            HostEntry {
                tx: Some(channel::<HostMsg>().0),
                cwd: cwd.clone(),
                canonical_cwd: canonical.clone(),
                commands: Some(dead_cmd_tx),
                ..HostEntry::default()
            },
        );
        pool.insert(
            id2,
            HostEntry {
                tx: Some(channel::<HostMsg>().0),
                cwd: cwd.clone(),
                canonical_cwd: canonical,
                commands: Some(live_cmd_tx),
                ..HostEntry::default()
            },
        );
    }
    let sent = reload_live_mcp(Some(&cwd));
    assert_eq!(sent, 1, "deve entregar McpRefresh ao motor vivo mesmo com o primeiro fechado");
    assert!(matches!(live_cmd_rx.try_recv(), Ok(UiCommand::McpRefresh)));
    let mut pool = lock(&POOL);
    pool.remove(&id1);
    pool.remove(&id2);
}

#[test]
fn live_effort_for_anthropic_allows_xhigh_only_on_supported_models() {
    assert_eq!(
        live_effort_for("anthropic", "claude-opus-4-7", "xhigh"),
        Some(ReasoningEffort::XHigh),
        "modelos Claude >= 4.7 devem aceitar xhigh na troca ao vivo"
    );
    assert_eq!(
        live_effort_for("anthropic", "claude-opus-4-6", "xhigh"),
        None,
        "Claude 4.6 não lista xhigh e deve recusar troca ao vivo"
    );
}
