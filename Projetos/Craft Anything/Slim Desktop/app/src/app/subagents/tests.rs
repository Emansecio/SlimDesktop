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
    assert!(
        prompt.contains("contexto isolável") && prompt.contains("sem delegação redundante"),
        "diretiva /subagents deve orientar por isolamento de contexto sem impor delegação cega: {prompt}"
    );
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
        provider: None,
        model: None,
        model_tier: Default::default(),
        worktree_path: None,
        pending_steers: 0,
        queued_messages: 0,
        uncached_input_tokens: 0,
        reasoning_tokens: 0,
        turns_used: 0,
        max_turns: 40,
        total_steps: 0,
        update_seq: 0,
        tool_call_id: None,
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
        "2 passos · 15,4k tok · 80% cache · claude-sonnet-4 · wt"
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
    // Um vigia calado há mais que o limiar informado que já tinha visto os subagentes como estão agora.
    let silent_for = |app: &mut App, secs: f64| {
        let now = app.now_s();
        let long_ago = now - secs;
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
    // Com 35 s de silêncio durante delegação (limiar de 90 s), ainda NÃO dispara aviso falso.
    silent_for(&mut app, crate::watchdog::PROMPT_S + 5.0);
    app.tick_watch(true);
    assert!(!app.watch[&sid].prompt_open());
    // Agente e subagentes calados além de 90 s: aí sim é um aviso, e ele fala dos subagentes.
    silent_for(&mut app, 95.0);
    app.tick_watch(true);
    assert!(app.watch[&sid].prompt_open());
    assert_eq!(
        app.doing_now(sid).stall_copy("35 s").0,
        "O subagente não dá sinal há 35 s"
    );
    // O subagente avançou desde a última conferência: o agente está esperando, não parado.
    silent_for(&mut app, 95.0);
    sub.steps.push(step("bash", "cargo test", true));
    set(vec![sub.clone()]);
    app.tick_watch(true);
    assert!(app.watch[&sid].stall(app.now_s()) < 1.0 && !app.watch[&sid].prompt_open());
    // Só restam pausados: a vez é da pessoa, o tempo não conta.
    sub.status = SubagentStatus::Paused;
    set(vec![sub.clone()]);
    silent_for(&mut app, 95.0);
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
    silent_for(&mut app, crate::watchdog::PROMPT_S + 5.0);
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
        subagent_tool_label(
            "subagent",
            r#"{"role":"Auditar sessão","prompt":"..."}"#,
            true
        ),
        Some(("Subagente", "Auditar sessão".into()))
    );
    assert_eq!(
        subagent_tool_label(
            "subagent_control",
            r#"{"action":"wait","id":"sub-2"}"#,
            true
        ),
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
    let (meta, body) =
        split_subagent_output("[subagent sub-2 · Auditar · 3 passos]\n## Achados\n- item");
    assert_eq!(meta, Some("sub-2 · Auditar · 3 passos"));
    assert_eq!(body, "## Achados\n- item");
}

#[test]
fn auto_open_subagents_panel_switches_ws_project_before_setting_tab() {
    let ctx = crate::app::tests::headless();
    let tag = std::process::id();
    let dir_a = std::env::temp_dir().join(format!("slim-sub-cross-a-{tag}"));
    let dir_b = std::env::temp_dir().join(format!("slim-sub-cross-b-{tag}"));
    let _ = std::fs::create_dir_all(&dir_a);
    let _ = std::fs::create_dir_all(&dir_b);

    let mut st = Store::default();
    st.settings.reduce_motion = true;
    st.settings.show_workspace = true;
    let pid_a = st.add_project("A", dir_a.clone(), AgentKind::Slim, Autonomy::Edit);
    let pid_b = st.add_project("B", dir_b.clone(), AgentKind::Slim, Autonomy::Edit);
    let sid_a = st.add_session(pid_a);
    let sid_b = st.add_session(pid_b);
    st.selected_session = Some(sid_b);

    let mut app = App::new(st, None, None);
    let agent_sid = format!("auto-cross-proj-{tag}");
    app.store.session_mut(sid_b).unwrap().agent_session = Some(agent_sid.clone());
    app.ws.tab = Some(WsTab::Files);

    // Quadro 1: abre o projeto B com o painel em Arquivos (`ws.project == Some(pid_b)`).
    let mut out = ctx.run_ui(crate::app::tests::input(0.0, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Files));

    // Troca para A (salva `ws_saved[B] = Files`, `ws.project == Some(A)`) e fecha o painel.
    app.select_session(sid_a);
    let mut out = ctx.run_ui(crate::app::tests::input(0.1, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert_eq!(app.ws.project, Some(pid_a));
    assert_eq!(
        app.ws_saved.get(&pid_b).and_then(|w| w.tab),
        Some(WsTab::Files)
    );

    app.store.settings.show_workspace = false;
    let mut out = ctx.run_ui(crate::app::tests::input(0.2, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();

    // Seleciona sessão de B com o painel fechado (`ws.project` continua em A) e dispara subagente.
    app.select_session(sid_b);
    assert_eq!(app.ws.project, Some(pid_a));
    crate::slim::demo_live_subagents(&dir_b, &agent_sid, vec![info(SubagentStatus::Running)]);

    let mut out = ctx.run_ui(crate::app::tests::input(0.3, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();

    assert!(app.store.settings.show_workspace);
    assert_eq!(app.ws.project, Some(pid_b));
    assert_eq!(app.ws.tab, Some(WsTab::Subagents));
    assert_ne!(
        app.ws_saved.get(&pid_a).and_then(|w| w.tab),
        Some(WsTab::Subagents)
    );

    crate::slim::demo_live_subagents(&dir_b, &agent_sid, Vec::new());
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn prop_r5_z5_2_auto_open_subagents_panel_switches_ws_project() {
    let ctx = crate::app::tests::headless();
    let base_tabs = [
        WsTab::Files,
        WsTab::Changes,
        WsTab::Terminal,
        WsTab::Context,
    ];
    let active_statuses = [
        SubagentStatus::Running,
        SubagentStatus::Paused,
        SubagentStatus::Queued,
    ];
    let time = std::cell::Cell::new(0.0_f64);
    let next_t = || {
        let v = time.get() + 0.05;
        time.set(v);
        v
    };

    crate::prop_harness::check_no_shrink(
        "prop_r5_z5_2_auto_open_subagents",
        6,
        |r| {
            let n_proj = r.range(2, 4);
            let init_tabs: Vec<WsTab> = (0..n_proj).map(|_| *r.pick(&base_tabs)).collect();
            let ops = r.vec_of(2, 4, |rng| {
                let from_idx = rng.usize(n_proj);
                let to_idx = (from_idx + 1 + rng.usize(n_proj - 1)) % n_proj;
                let status = *rng.pick(&active_statuses);
                (from_idx, to_idx, status)
            });
            (n_proj, init_tabs, ops)
        },
        |(n_proj, init_tabs, ops)| {
            let dir = crate::util::TestDir::new("prop-r5-z5-2");
            let mut st = Store::default();
            st.settings.reduce_motion = true;
            st.settings.show_workspace = true;

            let mut pdirs = Vec::with_capacity(*n_proj);
            let mut pids = Vec::with_capacity(*n_proj);
            let mut sids = Vec::with_capacity(*n_proj);
            let mut agent_sids = Vec::with_capacity(*n_proj);

            for i in 0..*n_proj {
                let pdir = dir.path().join(format!("proj-{i}"));
                std::fs::create_dir_all(&pdir).unwrap();
                let pid = st.add_project(
                    &format!("P{i}"),
                    pdir.clone(),
                    AgentKind::Slim,
                    Autonomy::Edit,
                );
                let sid = st.add_session(pid);
                let agent_sid = format!("prop-r5-z5-2-{}-{i}", std::process::id());
                st.session_mut(sid).unwrap().agent_session = Some(agent_sid.clone());
                pdirs.push(pdir);
                pids.push(pid);
                sids.push(sid);
                agent_sids.push(agent_sid);
            }
            st.selected_session = Some(sids[0]);

            let mut app = App::new(st, None, None);
            let step = |app: &mut App| {
                let mut out = ctx.run_ui(crate::app::tests::input(next_t(), vec![]), |ui| {
                    app.frame(ui)
                });
                out.textures_delta.clear();
            };

            let mut expected_saved = init_tabs.clone();
            for i in 0..*n_proj {
                app.select_session(sids[i]);
                app.store.settings.show_workspace = true;
                step(&mut app);
                app.ws.tab = Some(expected_saved[i]);
                step(&mut app);
            }

            let cleanup_live = || {
                for i in 0..*n_proj {
                    crate::slim::demo_live_subagents(&pdirs[i], &agent_sids[i], Vec::new());
                }
            };

            for &(from_idx, to_idx, status) in ops {
                // Garante painel fechado em `from_idx` com sua aba salva intacta.
                app.select_session(sids[from_idx]);
                app.store.settings.show_workspace = true;
                step(&mut app);
                app.ws.tab = Some(expected_saved[from_idx]);
                step(&mut app);
                app.store.settings.show_workspace = false;
                step(&mut app);

                // Limpa subagentes anteriores, troca sessão para `to_idx` com o painel fechado
                // (logo `ws.project` ainda é `from_idx`), e dispara subagente ativo em `to_idx`.
                cleanup_live();
                app.subagent_ui.panel_opened.remove(&sids[to_idx]);
                app.select_session(sids[to_idx]);
                if app.ws.project != Some(pids[from_idx]) {
                    cleanup_live();
                    return Err("precondition failed: ws.project changed while closed".into());
                }
                crate::slim::demo_live_subagents(
                    &pdirs[to_idx],
                    &agent_sids[to_idx],
                    vec![info(status)],
                );
                step(&mut app);

                expected_saved[to_idx] = WsTab::Subagents;
                if !app.store.settings.show_workspace
                    || app.ws.project != Some(pids[to_idx])
                    || app.ws.tab != Some(WsTab::Subagents)
                {
                    cleanup_live();
                    return Err(format!(
                        "auto_open failed to switch ws project: open={} proj={:?} exp={:?} tab={:?}",
                        app.store.settings.show_workspace,
                        app.ws.project,
                        Some(pids[to_idx]),
                        app.ws.tab
                    ));
                }

                for i in 0..*n_proj {
                    if i == to_idx {
                        continue;
                    }
                    let got = app.ws_saved.get(&pids[i]).and_then(|w| w.tab);
                    if got != Some(expected_saved[i]) {
                        cleanup_live();
                        return Err(format!(
                            "corrupted saved tab for project {i}: got {got:?}, expected {:?}",
                            Some(expected_saved[i])
                        ));
                    }
                }
            }

            cleanup_live();
            Ok(())
        },
    );
}

#[test]
fn cancel_all_requires_two_step_confirmation() {
    let dir = crate::util::TestDir::new("subagents-cancel-confirm");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("cancel-confirm-test".into());
    let mut s2 = info(SubagentStatus::Paused);
    s2.id = "s2".into();
    crate::slim::demo_live_subagents(
        dir.path(),
        "cancel-confirm-test",
        vec![info(SubagentStatus::Running), s2],
    );

    let ctx = crate::app::tests::headless();
    ctx.enable_accesskit();
    let find_btn = |out: &egui::FullOutput, label: &str| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .into_iter()
            .flat_map(|u| &u.nodes)
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
    };

    let out0 = crate::app::tests::run_frame(&ctx, 0.05, |ui| app.subagents_tab(ui));
    let cancel_pos = find_btn(&out0, "Cancelar todos").expect("botão Cancelar todos");
    assert!(app.subagent_ui.cancel_all_confirm.is_none());

    // 1º clique arma a confirmação inline sem cancelar os subagentes.
    crate::app::tests::click_at(&ctx, cancel_pos, 0.10, |ui| app.subagents_tab(ui));
    assert!(app.subagent_ui.cancel_all_confirm.is_some());
    let out1 = crate::app::tests::run_frame(&ctx, 0.15, |ui| app.subagents_tab(ui));
    assert!(find_btn(&out1, "Cancelar todos").is_none());
    let confirm_pos = find_btn(&out1, "Cancelar 2?").expect("botão Cancelar 2?");

    // Esc desarma a confirmação.
    let _ = ctx.run_ui(
        crate::app::tests::input(
            0.20,
            vec![crate::app::tests::key_ev(
                Key::Escape,
                egui::Modifiers::NONE,
            )],
        ),
        |ui| app.subagents_tab(ui),
    );
    assert!(app.subagent_ui.cancel_all_confirm.is_none());

    // Reabre confirmação e confirma no 2º clique.
    crate::app::tests::click_at(&ctx, cancel_pos, 0.25, |ui| app.subagents_tab(ui));
    assert!(app.subagent_ui.cancel_all_confirm.is_some());
    crate::app::tests::click_at(&ctx, confirm_pos, 0.30, |ui| app.subagents_tab(ui));
    assert!(app.subagent_ui.cancel_all_confirm.is_none());

    crate::slim::demo_live_subagents(dir.path(), "cancel-confirm-test", Vec::new());
}

#[test]
fn match_tool_subagent_prefers_tool_call_id_and_detail_handles_esc_and_file_request() {
    let mut s1 = info(SubagentStatus::Completed);
    s1.id = "sa-1".into();
    s1.role = "Pesquisar".into();
    s1.tool_call_id = Some("call-1".into());
    let mut s2 = info(SubagentStatus::Running);
    s2.id = "sa-2".into();
    s2.role = "Pesquisar".into();
    s2.tool_call_id = Some("call-2".into());
    let live = vec![s1, s2];
    let meta = crate::app::widgets::SubagentToolMeta {
        role: Some("Pesquisar".into()),
        ..Default::default()
    };
    let hit = match_tool_subagent_cached("call-2", Some(&meta), None, &live).unwrap();
    assert_eq!(hit.id, "sa-2");
    // Namespaced call_id from `slim-cli` (`run-N:<raw_call_id>`) must still correlate cleanly.
    let scoped_hit = match_tool_subagent_cached("run-7:call-2", Some(&meta), None, &live).unwrap();
    assert_eq!(scoped_hit.id, "sa-2");
    let scoped_first =
        match_tool_subagent_cached("run-7:call-1", Some(&meta), None, &live).unwrap();
    assert_eq!(scoped_first.id, "sa-1");

    // End-to-end `slim-core` summary -> `project::tool_input` -> `ToolFacts` -> PT-BR label while running.
    let sub_summary = slim_core::tools::summarize_tool_arguments_for(
        "subagent",
        r#"{"role":"Auditar auth","prompt":"ler src/auth.rs"}"#,
    );
    let (sub_json, _) = crate::slim::test_tool_input("subagent", &sub_summary);
    let sub_facts = crate::app::widgets::ToolFacts::read("subagent", &sub_json);
    let sub_meta = sub_facts
        .subagent
        .expect("subagent meta parsed while running");
    assert_eq!(sub_meta.role.as_deref(), Some("Auditar auth"));
    assert_eq!(
        subagent_tool_label_from_meta("subagent", &sub_meta, true),
        Some(("Subagente", "Auditar auth".into()))
    );

    let ctrl_summary = slim_core::tools::summarize_tool_arguments_for(
        "subagent_control",
        r#"{"action":"pause","id":"sub-2"}"#,
    );
    let (ctrl_json, _) = crate::slim::test_tool_input("subagent_control", &ctrl_summary);
    let ctrl_facts = crate::app::widgets::ToolFacts::read("subagent_control", &ctrl_json);
    let ctrl_meta = ctrl_facts
        .subagent
        .expect("subagent_control meta parsed while running");
    assert_eq!(ctrl_meta.action.as_deref(), Some("pause"));
    assert_eq!(ctrl_meta.id.as_deref(), Some("sub-2"));
    assert_eq!(
        subagent_tool_label_from_meta("subagent_control", &ctrl_meta, true),
        Some(("Pausou subagente", "sub-2".into()))
    );

    // Live elapsed advances smoothly using captured_at even without intermediate events (D8b).
    let mut ticking = info(SubagentStatus::Running);
    ticking.elapsed_ms = 2_000;
    let three_secs_ago = Instant::now() - Duration::from_secs(3);
    let live_ms = crate::slim::live_elapsed_ms(&ticking, three_secs_ago);
    assert!(
        live_ms >= 4_900,
        "live_elapsed_ms should advance from captured_at, got {live_ms}"
    );

    // `subagent_detail_view` drena `file_request_id()` e fecha com `Esc`.
    let dir = crate::util::TestDir::new("subagents-detail-esc-file");
    std::fs::write(dir.join("src_a.rs"), "fn main() {}\n").unwrap();
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("detail-esc-test".into());
    crate::slim::demo_live_subagents(dir.path(), "detail-esc-test", live);
    app.subagent_ui.focus = Some((sid, "sa-2".into()));

    let ctx = crate::app::tests::headless();
    set_temp(&ctx, file_request_id(), "src_a.rs".to_string());
    let _ = crate::app::tests::run_frame(&ctx, 0.05, |ui| {
        assert!(app.subagent_detail_view(ui, sid));
    });
    assert!(
        ctx.data_mut(|d| d.remove_temp::<String>(file_request_id()))
            .is_none(),
        "subagent_detail_view must drain file_request_id()"
    );
    assert!(app.subagent_ui.focus.is_some());

    let _ = ctx.run_ui(
        crate::app::tests::input(
            0.10,
            vec![crate::app::tests::key_ev(
                Key::Escape,
                egui::Modifiers::NONE,
            )],
        ),
        |ui| {
            let _ = app.subagent_detail_view(ui, sid);
        },
    );
    assert!(
        app.subagent_ui.focus.is_none(),
        "Escape must close subagent_detail_view"
    );
    crate::slim::demo_live_subagents(dir.path(), "detail-esc-test", Vec::new());
}

#[test]
fn render_subagent_md_handles_multibyte_utf8_prefix_reset_without_panicking() {
    let dir = crate::util::TestDir::new("subagents-md-utf8-boundary");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("utf8-md-test".into());

    // Primeiro quadro: ASCII com parágrafo estável em índice ímpar (byte 5: "abc\n\n").
    let mut sub = info(SubagentStatus::Running);
    sub.id = "sa-utf8".into();
    sub.live_text = "abc\n\nrestante".into();
    crate::slim::demo_live_subagents(dir.path(), "utf8-md-test", vec![sub.clone()]);
    app.subagent_ui.focus = Some((sid, "sa-utf8".into()));

    let ctx = crate::app::tests::headless();
    let _ = crate::app::tests::run_frame(&ctx, 0.05, |ui| {
        assert!(app.subagent_detail_view(ui, sid));
    });
    assert_eq!(
        app.subagent_ui
            .live_md
            .get(&(sid, "sa-utf8".into()))
            .unwrap()
            .stable_bytes,
        5
    );

    // Segundo quadro: texto UTF-8 onde byte 5 cai no meio do 3º 'é' (não é char boundary).
    sub.live_text = "ééééé\n\nconteúdo novo maior que antes".into();
    crate::slim::demo_live_subagents(dir.path(), "utf8-md-test", vec![sub]);
    let _ = crate::app::tests::run_frame(&ctx, 0.10, |ui| {
        assert!(app.subagent_detail_view(ui, sid));
    });
    crate::slim::demo_live_subagents(dir.path(), "utf8-md-test", Vec::new());
}

#[test]
fn awaits_subagents_survives_interleaved_status_messages() {
    let msgs = vec![
        Msg::User {
            text: "audite".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Tool {
            id: "run-1:c1".into(),
            name: "subagent".into(),
            input: r#"{"role":"Audit"}"#.into(),
            output: None,
            is_error: false,
            started_ms: 10,
            ended_ms: 0,
        },
        Msg::Status {
            text: "Tentando novamente após limite de taxa…".into(),
            is_error: false,
            at_ms: 20,
        },
    ];
    assert!(
        awaits_subagents(&msgs),
        "Msg::Status arriving mid-wait must not break awaits_subagents"
    );
}

#[test]
fn drop_runs_closes_local_pending_key_and_resets_subagent_sync() {
    let dir = crate::util::TestDir::new("subagents-drop-local-key");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    let mut app = App::new(st, None, None);
    let local_key = format!("__local_{sid}");
    crate::slim::demo_live_subagents(dir.path(), &local_key, vec![info(SubagentStatus::Running)]);
    assert_eq!(crate::slim::subagents_pulse(dir.path(), &local_key).live, 1);

    app.ui_state_mut(sid).live_subagent_synced = 1234;
    app.drop_runs(sid);
    assert_eq!(
        crate::slim::subagents_pulse(dir.path(), &local_key).live,
        0,
        "drop_runs must clear __local_{{sid}} when agent_session is None"
    );
    assert_eq!(app.ui_state(sid).map_or(0, |u| u.live_subagent_synced), 0);
}

#[test]
fn subagent_detail_view_surfaces_parent_ask_card() {
    let dir = crate::util::TestDir::new("subagents-detail-ask-card");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    app.store.session_mut(sid).unwrap().agent_session = Some("detail-ask-test".into());
    let mut sub = info(SubagentStatus::Running);
    sub.id = "sa-ask".into();
    crate::slim::demo_live_subagents(dir.path(), "detail-ask-test", vec![sub]);
    app.subagent_ui.focus = Some((sid, "sa-ask".into()));
    app.asks.insert(
        sid,
        crate::app::PendingAsk {
            id: "req-1".into(),
            kind: crate::agent::AskKind::Approval,
            text: "Executar cargo test?".into(),
            options: Vec::new(),
            draft: String::new(),
        },
    );
    let ctx = crate::app::tests::headless();
    let _ = crate::app::tests::run_frame(&ctx, 0.05, |ui| {
        assert!(app.subagent_detail_view(ui, sid));
    });
    // `ask_card` registers its animation/announcement state when rendered.
    assert!(
        ctx.animate_bool_with_time(Id::unique(("pedido", sid)), true, 0.0) > 0.0,
        "parent ask_card must be rendered while subagent_detail_view is open"
    );
    crate::slim::demo_live_subagents(dir.path(), "detail-ask-test", Vec::new());
}

#[test]
fn subagent_model_label_shows_provider_only_when_different_from_parent() {
    let mut sub = info(SubagentStatus::Running);
    sub.provider = Some("devin".into());
    sub.model = Some("claude-sonnet-4-6".into());

    assert_eq!(
        subagent_model_label(&sub, Some("openai-codex")).as_deref(),
        Some("Devin / claude-sonnet-4-6")
    );
    assert_eq!(
        subagent_model_label(&sub, Some("devin")).as_deref(),
        Some("claude-sonnet-4-6")
    );
    let meta = subagent_row_meta_for(&sub, 5_000, Some("anthropic"));
    assert!(meta.contains("Devin / claude-sonnet-4-6"), "{meta}");

    sub.provider = Some("clinepass".into());
    sub.model = Some("cline-pass/kimi-k3".into());
    assert!(!subagent_is_cross_provider(&sub, Some("cline-pass")));
    assert_eq!(
        subagent_model_label(&sub, Some("cline-pass")).as_deref(),
        Some("kimi-k3")
    );
    assert!(subagent_is_cross_provider(&sub, Some("anthropic")));
    assert_eq!(
        subagent_model_label(&sub, Some("anthropic")).as_deref(),
        Some("ClinePass / kimi-k3")
    );
}
