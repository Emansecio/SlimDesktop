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
        local_session_key: None,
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
            wait_prior: None,
            model: false,
            effort: false,
            mode,
            images,
            pending_images: Vec::new(),
            refused: false,
            options: Vec::new(),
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
fn session_id_cannot_leave_the_sessions_folder() {
    for bad in ["", "../x", "a/b", "a.b", "a b"] {
        assert!(session_path(Path::new("/proj"), bad).is_none(), "{bad:?}");
        assert!(
            build_args(&req(Some(bad), Autonomy::Edit, "", "x"), None).is_err(),
            "{bad:?}"
        );
    }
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
    // Com live_busy_expected > 0, um BUSY consome o slot ao vivo sem roubar o slot da imagem.
    let mut with_live = gated(Some(OperatingMode::Auto), 1);
    with_live.live_busy_expected = 1;
    let (st, out) = feed_into(
        with_live,
        vec![
            UiEvent::Notification {
                message: BUSY.into(),
            },
            UiEvent::ModeChanged {
                mode: OperatingMode::Auto,
            },
        ],
    );
    assert!(
        st.busy
            && st.live_busy_expected == 0
            && st.gate.as_ref().is_some_and(|g| g.refused && g.images == 1)
            && st.cmds.is_empty()
            && out.is_empty()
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
fn cumulative_acp_usage_updates_cache_billing_without_inflating_context_meter() {
    // Sessão ACP multi-step (ex.: 13 chamadas no mesmo session/prompt):
    // ContextUsage reporta a ocupação real (58.160) e CumulativeUsage traz o faturamento
    // acumulado (479.747) que alimenta Prompt cache e done_summary sem inflar a janela.
    let (st, out) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::UsageEstimate {
            request_id: 1,
            context_tokens: 26_475,
            context_window_tokens: 1_000_000,
        },
        UiEvent::ContextUsage {
            used_tokens: 58_160,
            window_tokens: Some(1_000_000),
        },
        UiEvent::CumulativeUsage {
            uncached_input_tokens: 61_837,
            cache_read_tokens: 402_830,
            cache_write_tokens: 0,
            output_tokens: 15_080,
            reasoning_tokens: 3_107,
        },
    ]);
    assert_eq!(st.usage.context, (58_160, 1_000_000));
    assert!(
        !out.iter()
            .any(|ev| matches!(ev, AgentEvent::Context { used, .. } if *used > 100_000)),
        "medidor de contexto não pode receber a soma cumulativa: {out:?}"
    );
    let summary = done_summary(&st);
    assert!(
        summary.contains("464.667 tokens de entrada, 15.080 de saída")
            && summary.contains("86% cache"),
        "resumo de faturamento deve manter totais cumulativos: {summary:?}"
    );
    let mut ct = ContextTelemetry::default();
    for upd in st.usage.context_updates {
        apply_context_update(&mut ct, upd);
    }
    assert_eq!(ct.estimated_tokens, 58_160);
    assert_eq!(ct.cache_read_tokens, 402_830);
    assert_eq!(ct.uncached_input_tokens, 61_837);
    assert_eq!(ct.output_tokens, 15_080);
    assert_eq!(ct.cache_hit_pct(), Some(86));
    assert_eq!(ct.last_cache_read_tokens, 0);

    // Provedor ACP sem `usage_update` (ex.: Qoder multi-step): CumulativeUsage sozinho
    // mantém a estimativa local e nunca sobrescreve a janela de contexto.
    let (st2, _) = feed(vec![
        UiEvent::run_started(1),
        UiEvent::UsageEstimate {
            request_id: 1,
            context_tokens: 26_475,
            context_window_tokens: 1_000_000,
        },
        UiEvent::CumulativeUsage {
            uncached_input_tokens: 61_837,
            cache_read_tokens: 402_830,
            cache_write_tokens: 0,
            output_tokens: 15_080,
            reasoning_tokens: 0,
        },
    ]);
    assert_eq!(st2.usage.context, (26_475, 1_000_000));
}
