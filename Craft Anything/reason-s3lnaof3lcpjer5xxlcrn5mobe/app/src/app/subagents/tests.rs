use super::*;
use crate::fmt::compact_secs;

#[test]
fn subagents_chip_puts_running_before_paused_and_ended_last() {
    assert_eq!(
        subagents_summary(2, 1, 5, 1),
        "2 subagentes rodando · 1 pausado"
    );
    assert_eq!(subagents_summary(1, 0, 1, 0), "1 subagente rodando");
    assert_eq!(subagents_summary(0, 2, 3, 1), "2 subagentes em pausa");
    assert_eq!(subagents_summary(0, 0, 3, 0), "3 subagentes concluídos");
    assert_eq!(
        subagents_summary(0, 0, 3, 1),
        "3 subagentes concluídos · 1 falhou"
    );
}

#[test]
fn subagents_command_parses_and_builds_parallel_directive() {
    assert_eq!(subagents_task("/subagents"), Some(""));
    assert_eq!(
        subagents_task("/subagents   analise os módulos  "),
        Some("analise os módulos")
    );
    assert_eq!(subagents_task("/subagentsx foo"), None);
    assert_eq!(subagents_task("oi /subagents foo"), None);
    let prompt = compose_subagents_prompt("audite auth e billing");
    assert!(prompt.contains("audite auth e billing"));
    assert!(prompt.contains("subagent"));
    assert!(prompt.contains("6"));
}

fn info(status: SubagentStatus) -> SubagentInfo {
    SubagentInfo {
        id: "s1".into(),
        role: "Auditar auth".into(),
        prompt_summary: String::new(),
        mode: slim_core::OperatingMode::Auto,
        status,
        activity: String::new(),
        steps: Vec::new(),
        live_text: String::new(),
        thinking: false,
        live_thinking: String::new(),
        result: None,
        error: None,
        elapsed_ms: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        model: None,
        worktree_path: None,
        pending_steers: 0,
        queued_messages: 0,
    }
}

fn step(name: &str, target: &str, running: bool) -> crate::slim::SubagentStep {
    crate::slim::SubagentStep {
        id: name.into(),
        name: name.into(),
        target: target.into(),
        running,
        is_error: false,
        duration_ms: 0,
        preview: String::new(),
        started_elapsed_ms: 0,
    }
}

#[test]
fn subagent_now_line_covers_live_paused_queued_and_finished() {
    let mut s = info(SubagentStatus::Running);
    // Sem passo nem atividade: frase genérica.
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Trabalhando…"));
    // Atividade do motor (só a primeira linha não vazia).
    s.activity = "\n  Pensando…  \nresto".into();
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Pensando…"));
    // O passo em andamento vence a atividade, com o verbo no gerúndio.
    s.steps = vec![
        step("grep", "token", false),
        step("read", "src/auth.rs", true),
    ];
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Lendo src/auth.rs"));
    s.steps = vec![step("bash", "cargo test", true)];
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando cargo test"));
    // Ferramenta sem alvo: só o verbo.
    s.steps = vec![step("bash", "", true)];
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando"));
    // Mensagens na fila ficam à parte (a frase pode ser cortada, a fila não).
    assert_eq!(queue_note(&s), None);
    s.queued_messages = 2;
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando"));
    assert_eq!(queue_note(&s).as_deref(), Some("2 na fila"));
    // Pausado, na fila e encerrados.
    s.status = SubagentStatus::Paused;
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Pausado"));
    s.status = SubagentStatus::Queued;
    assert_eq!(subagent_now_line(&s).as_deref(), Some("Aguardando vaga"));
    for done in [
        SubagentStatus::Completed,
        SubagentStatus::Cancelled,
        SubagentStatus::Failed,
    ] {
        s.status = done;
        assert_eq!(queue_note(&s), None, "terminado não tem fila");
        assert_eq!(
            subagent_now_line(&s),
            None,
            "{done:?} volta ao formato de 1 linha"
        );
    }
}

#[test]
fn subagent_meta_is_time_while_active_and_steps_without_duration() {
    let mut s = info(SubagentStatus::Running);
    assert_eq!(subagent_meta(&s), "0 s");
    s.elapsed_ms = 75_000;
    assert_eq!(subagent_meta(&s), "1 min");
    s.status = SubagentStatus::Completed;
    assert_eq!(subagent_meta(&s), "1 min");
    s.elapsed_ms = 400;
    s.steps = vec![step("read", "a", false)];
    assert_eq!(subagent_meta(&s), "1 passo");
    s.steps.push(step("read", "b", false));
    assert_eq!(subagent_meta(&s), "2 passos");
    s.input_tokens = 12_000;
    s.output_tokens = 3_400;
    s.cache_read_tokens = 9_600;
    s.model = Some("anthropic/claude-sonnet-4".into());
    s.worktree_path = Some("/tmp/wt-1".into());
    assert_eq!(
        subagent_row_meta(&s),
        "2 passos · 15.4k tok · 80% cache · claude-sonnet-4 · wt"
    );
    assert_eq!(compact_secs(59), "59 s");
    assert_eq!(compact_secs(3599), "59 min");
    assert_eq!(compact_secs(7300), "2 h");
}

#[test]
fn group_counts_and_summary() {
    let list: Vec<SubagentInfo> = [
        SubagentStatus::Running,
        SubagentStatus::Queued,
        SubagentStatus::Paused,
        SubagentStatus::Completed,
        SubagentStatus::Failed,
    ]
    .into_iter()
    .map(info)
    .collect();
    let c = group_counts(&list);
    assert_eq!(
        c,
        GroupCounts {
            total: 5,
            running: 1,
            queued: 1,
            paused: 1,
            failed: 1
        }
    );
    assert_eq!(
        group_summary(&c),
        "5 subagentes · 1 rodando · 1 na fila · 1 pausado · 1 falhou"
    );
    let paused = group_counts(&[
        info(SubagentStatus::Paused),
        info(SubagentStatus::Paused),
        info(SubagentStatus::Failed),
        info(SubagentStatus::Failed),
    ]);
    assert_eq!(
        group_summary(&paused),
        "4 subagentes · 2 pausados · 2 falharam"
    );
    assert_eq!(
        group_summary(&group_counts(&[info(SubagentStatus::Completed)])),
        "1 subagente"
    );
    assert_eq!(group_counts(&[]), GroupCounts::default());
}

#[test]
fn status_transition_only_flags_changes_seen_live() {
    let ctx = egui::Context::default();
    let id = Id::unique("sub-status-test");
    // Primeira vez: sem transição (nada de ✓ "acabou de terminar" ao abrir o app).
    let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
    assert_eq!(from, SubagentStatus::Completed);
    assert!(age.is_infinite());
    // Mesmo estado de novo: continua sem transição.
    assert!(
        status_transition(&ctx, id, SubagentStatus::Completed)
            .1
            .is_infinite()
    );

    let id = Id::unique("sub-status-test-2");
    status_transition(&ctx, id, SubagentStatus::Running);
    let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
    assert_eq!(
        from,
        SubagentStatus::Running,
        "lembra de onde veio para esmaecer o ícone"
    );
    assert_eq!(age, 0.0);
    let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
    assert_eq!(from, SubagentStatus::Running);
    assert!(age.is_finite() && age >= 0.0);
}

#[test]
fn subagents_panel_opens_once_per_batch_and_never_steals_an_open_tab() {
    let dir = std::env::temp_dir().join(format!("slim-sub-auto-{}", std::process::id()));
    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("auto-test".into());
    let set = |status: SubagentStatus| {
        crate::slim::demo_live_subagents(&dir, "auto-test", vec![info(status)])
    };

    app.auto_open_subagents_panel();
    assert!(
        !app.store.settings.show_workspace,
        "sem subagentes, nada abre"
    );
    set(SubagentStatus::Running);
    app.auto_open_subagents_panel();
    assert!(app.store.settings.show_workspace);
    assert!(
        app.ws.tab == Some(WsTab::Subagents),
        "abre direto na aba dos subagentes"
    );
    // A pessoa fecha: no mesmo lote o painel não volta.
    app.store.settings.show_workspace = false;
    app.auto_open_subagents_panel();
    assert!(!app.store.settings.show_workspace);
    // Todos terminam e um lote novo começa: abre de novo.
    set(SubagentStatus::Completed);
    app.auto_open_subagents_panel();
    set(SubagentStatus::Paused);
    app.auto_open_subagents_panel();
    assert!(app.store.settings.show_workspace);
    // Painel já aberto em outra aba: fica nela.
    app.ws.tab = Some(WsTab::Files);
    set(SubagentStatus::Cancelled);
    app.auto_open_subagents_panel();
    set(SubagentStatus::Queued);
    app.auto_open_subagents_panel();
    assert!(app.ws.tab == Some(WsTab::Files));
    crate::slim::demo_live_subagents(&dir, "auto-test", Vec::new());
}

#[test]
fn a_new_engine_shows_its_finished_subagents() {
    let dir = std::env::temp_dir().join(format!("slim-sub-dismiss-{}", std::process::id()));
    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("dismiss-test".into());
    let set =
        |list: Vec<SubagentInfo>| crate::slim::demo_live_subagents(&dir, "dismiss-test", list);

    set(vec![info(SubagentStatus::Completed)]);
    app.dismiss_finished_subagents(sid);
    assert!(
        app.subagents_part(sid, false).is_none(),
        "o concluído dispensado sai do chip"
    );
    // O motor fechou e outro abriu: a lista zera e o primeiro subagente dele repete o id.
    set(Vec::new());
    app.dismiss_finished_subagents(sid);
    set(vec![info(SubagentStatus::Failed)]);
    assert!(
        app.subagents_part(sid, false).is_some(),
        "o que falhou no motor novo aparece"
    );
    set(Vec::new());
}

#[test]
fn pulse_mark_follows_real_progress_and_ignores_the_clock() {
    use crate::slim::SubagentPulse;
    let mut a = info(SubagentStatus::Running);
    let base = SubagentPulse::of(std::slice::from_ref(&a));
    assert_eq!((base.live, base.paused), (1, 0));
    // O relógio do subagente anda sozinho: não é avanço.
    a.elapsed_ms = 90_000;
    assert_eq!(SubagentPulse::of(std::slice::from_ref(&a)), base);
    // Cada sinal real muda a marca.
    let mut seen = vec![base.mark];
    let mut changed = |a: &SubagentInfo| {
        let mark = SubagentPulse::of(std::slice::from_ref(a)).mark;
        assert!(!seen.contains(&mark), "a marca deveria mudar");
        seen.push(mark);
    };
    a.steps.push(step("bash", "cargo test", true));
    changed(&a);
    a.steps[0].preview = "running 12 tests".into();
    changed(&a);
    a.steps[0].running = false;
    changed(&a);
    a.live_text = "Achei".into();
    changed(&a);
    a.output_tokens = 40;
    changed(&a);
    a.activity = "Pensando…".into();
    changed(&a);
    a.status = SubagentStatus::Completed;
    changed(&a);
    // Contagem: fila e rodando trabalham; pausado espera a pessoa; terminado não conta.
    let mix = [
        info(SubagentStatus::Queued),
        info(SubagentStatus::Running),
        info(SubagentStatus::Paused),
        info(SubagentStatus::Failed),
    ];
    let p = SubagentPulse::of(&mix);
    assert_eq!((p.live, p.paused), (2, 1));
}

#[test]
fn waiting_on_subagents_is_a_stall_only_when_they_stop_too() {
    let dir = std::env::temp_dir().join(format!("slim-sub-espera-{}", std::process::id()));
    let mut st = Store::default();
    let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    let s = app.store.session_mut(sid).unwrap();
    s.agent_session = Some("espera-test".into());
    s.messages.push(Msg::Tool {
        id: "t".into(),
        name: "subagent".into(),
        input: "{}".into(),
        output: None,
        is_error: false,
        started_ms: 0,
        ended_ms: 0,
    });
    let (h, _tx) = crate::slim::scripted_run();
    app.runs.insert(sid, h);
    let set = |list: Vec<SubagentInfo>| crate::slim::demo_live_subagents(&dir, "espera-test", list);
    // Um vigia calado há mais de 30 s que já tinha visto os subagentes como estão agora.
    let silent = |app: &mut App| {
        let now = app.now_s();
        let long_ago = now - crate::watchdog::PROMPT_S - 5.0;
        let mut w = crate::watchdog::Watch::new(long_ago);
        w.observe(long_ago, app.subagent_pulse(sid).mark);
        // Conferido a cada segundo sem ninguém olhando (um salto só seria lido como o
        // computador dormindo); a próxima conferência, com a pessoa, já vence.
        let mut t = long_ago + 1.0;
        while t <= now - 1.0 {
            w.tick(t, false);
            t += 1.0;
        }
        app.watch.insert(sid, w);
    };
    let mut sub = info(SubagentStatus::Running);
    set(vec![sub.clone()]);

    // Só esperando: uma mensagem vai já para o agente, sem fila.
    assert!(app.awaits_subagents(sid));
    // Agente e subagentes calados: aí sim é um aviso, e ele fala dos subagentes.
    silent(&mut app);
    app.tick_watch(true);
    assert!(app.watch[&sid].prompt_open());
    assert_eq!(
        app.doing_now(sid).stall_copy("35 s").0,
        "O subagente não dá sinal há 35 s"
    );
    // O subagente avançou desde a última conferência: o agente está esperando, não parado.
    silent(&mut app);
    sub.steps.push(step("bash", "cargo test", true));
    set(vec![sub.clone()]);
    app.tick_watch(true);
    assert!(app.watch[&sid].stall(app.now_s()) < 1.0 && !app.watch[&sid].prompt_open());
    // Só restam pausados: a vez é da pessoa, o tempo não conta.
    sub.status = SubagentStatus::Paused;
    set(vec![sub.clone()]);
    silent(&mut app);
    app.tick_watch(true);
    assert!(app.watch[&sid].stall(app.now_s()) < 1.0 && !app.watch[&sid].prompt_open());
    // Chamada respondida (subagente em segundo plano): o silêncio do agente volta a contar,
    // mesmo com o subagente avançando.
    sub.status = SubagentStatus::Running;
    set(vec![sub.clone()]);
    if let Some(Msg::Tool { output, .. }) = app.store.session_mut(sid).unwrap().messages.last_mut()
    {
        *output = Some("id s1".into());
    }
    silent(&mut app);
    sub.output_tokens = 99;
    set(vec![sub]);
    app.tick_watch(true);
    assert!(app.watch[&sid].prompt_open());
    assert_eq!(
        app.doing_now(sid).label().as_deref(),
        Some("1 subagente em paralelo")
    );
    assert!(
        !app.awaits_subagents(sid),
        "trabalhando por conta própria, o Enter volta a enfileirar"
    );
    set(Vec::new());
}

#[test]
fn completed_tone_settles_from_green_to_neutral() {
    let p = crate::theme::LIGHT;
    assert_eq!(subagent_tone(SubagentStatus::Completed, 0.0, &p), p.success);
    assert_eq!(subagent_tone(SubagentStatus::Completed, 1.0, &p), p.text3);
    assert_eq!(subagent_tone(SubagentStatus::Paused, 0.0, &p), p.warning);
    assert_eq!(subagent_tone(SubagentStatus::Failed, 1.0, &p), p.danger);
}

#[test]
fn subagent_step_duration_hides_zero_and_formats_ms_and_live_running() {
    let mut s = step("read", "a.rs", false);
    s.duration_ms = 0;
    assert_eq!(subagent_step_duration(&s, 5_000, true), "");
    s.duration_ms = 42;
    assert_eq!(subagent_step_duration(&s, 5_000, true), "42 ms");
    s.duration_ms = 1_460;
    assert_eq!(subagent_step_duration(&s, 5_000, true), "1,5 s");

    let mut running = step("bash", "cargo test", true);
    running.started_elapsed_ms = 2_000;
    assert_eq!(subagent_step_duration(&running, 2_400, true), "");
    assert_eq!(subagent_step_duration(&running, 4_500, true), "2,5 s");
}

#[test]
fn group_subagent_steps_folds_completed_exploration_and_keeps_live_and_actions() {
    let mut err_read = step("read", "missing.rs", false);
    err_read.is_error = true;
    let steps = vec![
        step("read", "a.rs", false),
        step("read", "b.rs", false),
        step("search", "auth", false),
        step("patch", "a.rs", false),
        err_read,
        step("read", "c.rs", true),
    ];
    let grouped = group_subagent_steps(&steps);
    assert_eq!(
        grouped,
        vec![
            SubagentTimelineItem::ExploreGroup {
                start: 0,
                len: 3,
                summary: "leu 2 arquivos · fez 1 busca".into(),
            },
            SubagentTimelineItem::Single(3),
            SubagentTimelineItem::Single(4),
            SubagentTimelineItem::Single(5),
        ]
    );
}

#[test]
fn subagent_now_line_and_inline_helpers_surface_thinking_and_clean_labels() {
    let mut s = info(SubagentStatus::Running);
    s.id = "sub-2".into();
    s.role = "Auditar sessão".into();
    s.thinking = true;
    s.live_thinking = "conferindo o ciclo de vida dos tokens".into();
    let now = subagent_now_line(&s).unwrap();
    assert!(now.starts_with("Pensando · "));
    assert!(now.contains("ciclo de vida"));

    assert_eq!(
        subagent_tool_label("subagent", r#"{"role":"Auditar sessão","prompt":"..."}"#, true),
        Some(("Subagente", "Auditar sessão".into()))
    );
    assert_eq!(
        subagent_tool_label("subagent_control", r#"{"action":"wait","id":"sub-2"}"#, true),
        Some(("Aguardando subagentes", "sub-2".into()))
    );

    let list = vec![s.clone()];
    assert_eq!(
        match_tool_subagent(
            r#"{"role":"Auditar sessão"}"#,
            Some("[subagent sub-2 · Auditar sessão · 2 passos · 900 ms]\nok"),
            &list
        )
        .map(|x| x.id.as_str()),
        Some("sub-2")
    );
    let (meta, body) = split_subagent_output("[subagent sub-2 · Auditar · 3 passos]\n## Achados\n- item");
    assert_eq!(meta, Some("sub-2 · Auditar · 3 passos"));
    assert_eq!(body, "## Achados\n- item");
}
