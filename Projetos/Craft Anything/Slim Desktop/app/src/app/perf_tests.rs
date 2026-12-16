use super::tests::{headless, input};
use super::*;

/// Sessão grande de exemplo: 240 mensagens com texto em markdown, código, edições e comandos.
fn big_store(sessions: usize) -> Store {
    big_store_turns(sessions, 40)
}

fn big_store_turns(sessions: usize, turns: usize) -> Store {
    let mut st = Store::default();
    let here = std::env::temp_dir();
    let pid = st.add_project("bench", here, AgentKind::Slim, crate::agent::Autonomy::Edit);
    let mut main = 0;
    for k in 0..sessions {
        let id = st.add_session(pid);
        st.session_mut(id).unwrap().title =
            format!("Sessão de exemplo número {k} com um título longo");
        main = id;
    }
    let s = st.session_mut(main).unwrap();
    for i in 0..turns {
        s.messages.push(Msg::User {
            text: format!("Pedido {i}: ajuste o parser e rode os testes."),
            at_ms: 1,
            model: String::new(),
        });
        s.messages.push(Msg::Thinking {
            text: "Vou olhar o parser primeiro. ".repeat(20),
            at_ms: 1,
        });
        s.messages.push(Msg::Tool { id: format!("e{i}"), name: "Edit".into(), input: format!("{{\"file_path\":\"src/parser{i}.rs\",\"old_string\":\"{}\",\"new_string\":\"{}\"}}", "a\\n".repeat(30), "b\\n".repeat(45)), output: Some("ok".into()), is_error: false, started_ms: 1, ended_ms: 2 });
        s.messages.push(Msg::Tool {
            id: format!("b{i}"),
            name: "Bash".into(),
            input: "{\"command\":\"cargo test --release\"}".into(),
            output: Some("test result: ok".into()),
            is_error: false,
            started_ms: 1,
            ended_ms: 2,
        });
        s.messages.push(Msg::Assistant { text: format!("Pronto. Mudei `parse_line` em **src/parser{i}.rs**:\n\n- trata `null`\n- aceita `\\r\\n`\n\n```rust\nfn parse(x: &str) -> Option<u32> {{\n    x.trim().parse().ok()\n}}\n```\n\nOs {} testes passaram.", i * 3) });
        s.messages.push(Msg::Status {
            text: "Concluído: 48 s, 9 passos".into(),
            is_error: false,
            at_ms: 1,
        });
    }
    st.selected_session = Some(main);
    st
}

/// A assinatura de texto distingue o que os caches precisam distinguir: tamanho, qualquer
/// byte (no meio de uma palavra de 8 e na sobra) e a ordem.
#[test]
fn text_sig_tells_texts_apart() {
    let base = "fn main() { println!(\"olá, mundo\"); } // comentário".repeat(3);
    let mut seen = std::collections::HashSet::new();
    assert!(seen.insert(text_sig("")));
    for n in 1..=base.len() {
        if base.is_char_boundary(n) {
            assert!(
                seen.insert(text_sig(&base[..n])),
                "prefixo de {n} bytes repetiu"
            );
        }
    }
    // Um byte trocado em cada posição (inclusive nos últimos 1 a 7, fora das palavras de 8).
    for i in 0..40 {
        let mut b = base.clone().into_bytes();
        b[i] = if b[i] == b'x' { b'y' } else { b'x' };
        if let Ok(t) = String::from_utf8(b) {
            assert!(seen.insert(text_sig(&t)), "troca na posição {i} repetiu");
        }
    }
    assert_ne!(
        text_sig("abcdefgh12345678"),
        text_sig("12345678abcdefgh"),
        "a ordem conta"
    );
    assert_ne!(
        text_sig("a\0"),
        text_sig("a"),
        "zeros no fim contam (o tamanho entra na conta)"
    );
    assert_eq!(text_sig(&base), text_sig(&base.clone()));
}

/// Pular os turnos fora da tela não pode mudar nada do que se vê: a mesma conversa, com e sem
/// pular (sem as alturas guardadas nenhum turno é pulado), tem de dar a mesma rolagem, a mesma
/// altura e os mesmos textos na tela, quadro a quadro.
#[test]
fn skipping_offscreen_turns_draws_the_same_screen() {
    fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(i32, i32, String)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, clip, out)),
            egui::Shape::Text(t) if t.visual_bounding_rect().intersects(clip) => out.push((
                t.pos.x.round() as i32,
                t.pos.y.round() as i32,
                t.galley.text().to_string(),
            )),
            _ => {}
        }
    }
    let store = || {
        let mut st = big_store_turns(3, 28);
        let ids: Vec<u64> = st.sessions.iter().map(|s| s.id).collect();
        for id in ids {
            let s = st.session_mut(id).unwrap();
            s.created_ms = s.created_ms.saturating_sub(10_000);
        }
        let sid = st.selected_session.unwrap();
        let s = st.session_mut(sid).unwrap();
        // Turnos de alturas bem diferentes, e um erro no meio (as ações dele mudam com o agente rodando).
        for (k, m) in s.messages.iter_mut().enumerate() {
            match m {
                Msg::Assistant { text } if k % 5 == 0 => text.push_str(
                    &"\n\nMais um parágrafo comprido para variar a altura. ".repeat(k % 7),
                ),
                Msg::User { text, at_ms, .. } => {
                    *at_ms = 1_700_000_000_000 + k as u64 * 3_600_000;
                    if k % 4 == 0 {
                        text.push_str(&" e mais um pedido".repeat(12));
                    }
                }
                Msg::Tool { is_error, .. } if k == 80 => *is_error = true,
                _ => {}
            }
        }
        st
    };
    let (ctx_a, ctx_b) = (headless(), headless());
    let (mut a, mut b) = (App::new(store(), None, None), App::new(store(), None, None));
    let sid = a.store.selected_session.unwrap();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1360.0, 860.0));
    let mut t = 0.0;
    let mut skipped_any = false;
    let mut step = |a: &mut App, b: &mut App, events: Vec<egui::Event>, what: &str| {
        t += 1.0 / 60.0;
        let mut seen = Vec::new();
        for (ctx, app, full) in [(&ctx_a, &mut *a, false), (&ctx_b, &mut *b, true)] {
            if full {
                app.tcache.turn_layout.clear();
            }
            let mut out = ctx.run_ui(input(t, events.clone()), |ui| app.frame(ui));
            out.textures_delta.clear();
            let mut shown = Vec::new();
            for s in &out.shapes {
                texts(&s.shape, s.clip_rect.intersect(screen), &mut shown);
            }
            shown.sort();
            seen.push((app.ui_state(sid).and_then(|u| u.chat_scroll_prev), shown));
        }
        skipped_any |= a.tcache.turn_layout.get(&sid).is_some_and(|l| {
            l.segs
                .iter()
                .filter(|s| {
                    s.height(a.tcache.turn_layout[&sid].segs[0].last.0)
                        .is_some()
                })
                .count()
                > 10
        });
        let (sa, sb) = (seen[0].0.unwrap(), seen[1].0.unwrap());
        assert!(
            (sa.0 - sb.0).abs() < 0.5 && (sa.1 - sb.1).abs() < 0.5,
            "{what} (t={t:.2}): rolagem e altura {sa:?} != {sb:?}"
        );
        assert_eq!(seen[0].1, seen[1].1, "{what} (t={t:.2}): textos na tela");
    };
    let wheel = |dy: f32| {
        vec![
            egui::Event::PointerMoved(egui::pos2(700.0, 400.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]
    };
    let key = |k: egui::Key| {
        vec![egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]
    };
    for _ in 0..8 {
        step(&mut a, &mut b, Vec::new(), "parado no fim");
    }
    for _ in 0..16 {
        step(&mut a, &mut b, wheel(350.0), "rolando para cima");
    }
    for _ in 0..6 {
        step(&mut a, &mut b, Vec::new(), "parado no meio");
    }
    for k in [egui::Key::ArrowUp, egui::Key::ArrowUp, egui::Key::ArrowDown] {
        step(&mut a, &mut b, key(k), "pedido anterior / próximo");
        for _ in 0..8 {
            step(&mut a, &mut b, Vec::new(), "depois de ir a um pedido");
        }
    }
    // Chega resposta no fim com a pessoa lendo o meio.
    for app in [&mut a, &mut b] {
        app.store
            .session_mut(sid)
            .unwrap()
            .messages
            .push(Msg::Assistant {
                text: String::new(),
            });
    }
    for k in 0..10 {
        for app in [&mut a, &mut b] {
            if let Some(Msg::Assistant { text }) =
                app.store.session_mut(sid).unwrap().messages.last_mut()
            {
                text.push_str(if k % 8 == 7 {
                    "\n\n```rust\nlet x = 1;\n```\n\n"
                } else {
                    "palavra `código` e **forte** "
                });
            }
        }
        step(&mut a, &mut b, Vec::new(), "resposta chegando");
    }
    for _ in 0..20 {
        step(&mut a, &mut b, wheel(-500.0), "rolando para baixo");
    }
    for _ in 0..4 {
        step(&mut a, &mut b, Vec::new(), "parado no fim de novo");
    }
    assert!(skipped_any, "o teste não exercitou o pulo de turnos");
}

/// Mede como o quadro parado escala com o tamanho da conversa (no fim e no meio dela).
/// `cargo test --release --bin slim-desktop -- --ignored perf_scaling --nocapture`
#[test]
#[ignore]
fn perf_scaling_with_session_size() {
    let ctx = headless();
    // PERF_LOOP=1: só a conversa grande, com quadros parados de sobra para um perfil por amostragem.
    let looping = std::env::var("PERF_LOOP").is_ok();
    for turns in if looping {
        vec![2000usize]
    } else {
        vec![40usize, 400, 2000]
    } {
        let mut app = App::new(big_store_turns(20, turns), None, None);
        let sid = app.store.selected_session.unwrap();
        let mut t = 0.0f64;
        let mut frame = |app: &mut App, events: Vec<egui::Event>| -> f64 {
            t += 1.0 / 60.0;
            let t0 = std::time::Instant::now();
            let mut out = ctx.run_ui(input(t, events), |ui| app.frame(ui));
            out.textures_delta.clear();
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
            std::hint::black_box(prims);
            t0.elapsed().as_secs_f64() * 1000.0
        };
        let first = frame(&mut app, Vec::new());
        for _ in 0..40 {
            frame(&mut app, Vec::new());
        }
        let n = if looping { 40_000 } else { 200 };
        // Mediana: com a máquina ocupada, a média vira a medida das outras coisas rodando.
        let med = |mut v: Vec<f64>| -> f64 {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let end = med((0..n).map(|_| frame(&mut app, Vec::new())).collect());
        // Rola até o meio da conversa (a roda desengata o "seguir o fim").
        let wheel = |dy: f32| {
            vec![
                egui::Event::PointerMoved(egui::pos2(700.0, 400.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, dy),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                },
            ]
        };
        let mut scroll = Vec::new();
        for _ in 0..120 {
            scroll.push(frame(&mut app, wheel(400.0)));
        }
        let scroll_max = scroll.iter().copied().fold(0.0f64, f64::max);
        let scroll_avg = med(scroll);
        for _ in 0..40 {
            frame(&mut app, Vec::new());
        }
        let mid = med((0..n).map(|_| frame(&mut app, Vec::new())).collect());
        // Resposta chegando no fim de uma conversa deste tamanho.
        app.runs
            .insert(sid, crate::agent::spawn_silent(60).unwrap());
        app.store
            .session_mut(sid)
            .unwrap()
            .messages
            .push(Msg::Assistant {
                text: String::new(),
            });
        let mut live = Vec::new();
        for k in 0..n {
            if let Some(Msg::Assistant { text }) =
                app.store.session_mut(sid).unwrap().messages.last_mut()
            {
                text.push_str(if k % 40 == 39 {
                    "\n\n```rust\nlet x = 1;\n```\n\n"
                } else {
                    "palavra `código` e **forte** "
                });
            }
            live.push(frame(&mut app, Vec::new()));
        }
        if let Some(h) = app.runs.remove(&sid) {
            h.stop();
        }
        println!(
            "{turns:>5} turnos ({:>6} msgs): 1º {first:7.2} ms · parado no fim {end:6.3} · rolando {scroll_avg:6.3} (máx {scroll_max:6.2}) · parado no meio {mid:6.3} · resposta chegando {:6.3}",
            turns * 6,
            med(live)
        );
    }
}

/// Mede o custo de um quadro com uma sessão grande aberta. Rode com
/// `cargo test --release perf_frame -- --ignored --nocapture`.
#[test]
#[ignore]
fn perf_frame_with_a_big_session() {
    let t_start = std::time::Instant::now();
    let ctx = headless();
    let fonts = t_start.elapsed().as_secs_f64() * 1000.0;
    let mut app = App::new(big_store(150), None, None);
    let frame = |app: &mut App, t: f64| {
        let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    frame(&mut app, 0.0);
    let first = t_start.elapsed().as_secs_f64() * 1000.0;
    println!("partida: fontes {fonts:.1} ms, primeiro quadro pronto em {first:.1} ms");
    for k in 1..30 {
        frame(&mut app, k as f64);
    }
    let n = 300;
    let t0 = std::time::Instant::now();
    for k in 0..n {
        frame(&mut app, 100.0 + k as f64);
    }
    let per = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
    let t1 = std::time::Instant::now();
    let msgs = &app
        .store
        .session(app.store.selected_session.unwrap())
        .unwrap()
        .messages;
    for _ in 0..n {
        for m in msgs {
            if let Msg::Tool { name, input, .. } = m {
                std::hint::black_box((
                    edited_files(name, input),
                    edit_stats(name, input),
                    tool_summary(input),
                ));
            }
        }
        std::hint::black_box(activity_label(msgs));
    }
    let scan = t1.elapsed().as_secs_f64() * 1e6 / n as f64;
    // Busca na sidebar: ler todas as sessões de novo contra a lembrança da busca anterior.
    let t3 = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(
            app.store
                .sessions
                .iter()
                .filter(|s| store::session_matches(s, "parser"))
                .count(),
        );
    }
    let raw = t3.elapsed().as_secs_f64() * 1e6 / n as f64;
    let t4 = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(app.search_hits("parser").len());
    }
    let memo = t4.elapsed().as_secs_f64() * 1e6 / n as f64;
    println!("busca: lendo tudo {raw:.1} µs, com a lembrança {memo:.1} µs");
    // Salvar: montar o JSON (fica na tela) e gravar o arquivo (vai para outra thread).
    let path = std::env::temp_dir().join(format!("slim-desktop-bench-{}.json", store::now_ms()));
    let t5 = std::time::Instant::now();
    let bytes = serde_json::to_vec(&app.store).unwrap();
    let json = t5.elapsed().as_secs_f64() * 1000.0;
    let t6 = std::time::Instant::now();
    store::write_atomic(&path, &bytes).unwrap();
    let write = t6.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_file(&path);
    println!(
        "salvar: JSON {json:.2} ms ({} KB), gravar {write:.2} ms",
        bytes.len() / 1024
    );
    assert_eq!(app.drawn.messages, 240);
    // Resposta chegando aos pedaços com o agente rodando: o último texto muda a cada quadro.
    let sid = app.store.selected_session.unwrap();
    app.runs
        .insert(sid, crate::agent::spawn_silent(60).unwrap());
    app.store
        .session_mut(sid)
        .unwrap()
        .messages
        .push(Msg::Assistant {
            text: String::new(),
        });
    let t2 = std::time::Instant::now();
    for k in 0..n {
        if let Some(Msg::Assistant { text }) =
            app.store.session_mut(sid).unwrap().messages.last_mut()
        {
            text.push_str(if k % 40 == 39 {
                "\n\n```rust\nlet x = 1;\n```\n\n"
            } else {
                "palavra `código` e **forte** "
            });
        }
        frame(&mut app, 400.0 + k as f64 * 0.016);
    }
    let live = t2.elapsed().as_secs_f64() * 1000.0 / n as f64;
    if let Some(h) = app.runs.remove(&sid) {
        h.stop();
    }
    println!(
        "quadro: {per:.3} ms; com resposta chegando: {live:.3} ms; ler as entradas dos passos sem guardar: {scan:.1} µs"
    );
}

#[test]
#[ignore]
fn bench_50x_suite() {
    use std::time::Instant;

    fn median_us(mut samples: Vec<f64>) -> f64 {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    }

    // 1. Sidebar search across 200 sessions x 60 msgs (query refinement + 30 steady frames).
    let mut search_store = Store::default();
    let pid = search_store.add_project(
        "bench",
        std::env::temp_dir(),
        AgentKind::Slim,
        crate::agent::Autonomy::Edit,
    );
    for s_idx in 0..200 {
        let sid = search_store.add_session(pid);
        let s = search_store.session_mut(sid).unwrap();
        s.title = format!("Sessão de trabalho {s_idx:03}");
        for m_idx in 0..30 {
            s.messages.push(Msg::User {
                text: format!(
                    "Analise o módulo workspace_{m_idx} e valide os invariantes de concorrência sem travar."
                ),
                at_ms: 1_700_000_000_000 + m_idx as u64,
                model: String::new(),
            });
            let tail = if s_idx % 5 == 0 && m_idx == 29 {
                " O parser principal passou nos testes."
            } else {
                " Nenhuma alteração extra necessária aqui."
            };
            s.messages.push(Msg::Assistant {
                text: format!(
                    "Verificado bloco {m_idx} em src/modulo_{m_idx}.rs com sucesso.{tail}"
                ),
            });
        }
    }
    let mut app_search = App::new(search_store, None, None);
    let mut search_samples = Vec::new();
    let mut search_counts = Vec::new();
    for _ in 0..5 {
        app_search.sidebar.memo = (String::new(), Default::default());
        let t0 = Instant::now();
        let mut counts = Vec::new();
        for q in ["par", "pars", "parser"] {
            counts.push(app_search.search_hits(q).len());
        }
        for _ in 0..30 {
            counts.push(app_search.search_hits("parser").len());
        }
        search_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        search_counts = counts;
    }
    assert_eq!(search_counts[..3], [40, 40, 40]);

    // 2. Workspace @mention file ranking across 10,000 paths x 5 queries.
    let mut files = Vec::with_capacity(10_000);
    for i in 0..10_000usize {
        let sub = i % 25;
        let mod_name = match i % 5 {
            0 => "Widget",
            1 => "Sidebar",
            2 => "Parser",
            3 => "Transport",
            _ => "Settings",
        };
        files.push(format!(
            "src/layer_{sub:02}/sub_{}/Module{mod_name}_{i}.rs",
            (i / 25) % 20
        ));
    }
    let file_idx = workspace::FileIndex::new(files.clone());
    for q in ["wid", "widget", "parser", "sidebar_1", "transport_4"] {
        let hits = file_idx.match_files(q, 12);
        assert!(!hits.is_empty());
        assert_eq!(hits, file_idx.match_files(q, 12));
    }
    let mut mention_samples = Vec::new();
    let mut mention_checksum = 0usize;
    for _ in 0..7 {
        let t0 = Instant::now();
        let mut acc = 0usize;
        for q in ["wid", "widget", "parser", "sidebar_1", "transport_4"] {
            let hits = file_idx.match_files(q, 12);
            acc += hits.len() + hits.first().map_or(0, String::len);
        }
        mention_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        mention_checksum = acc;
    }
    assert!(mention_checksum > 0);

    // 3. Word diff over 80 pairs of ~195-token lines differing near both ends.
    let mut diff_lines_base = Vec::with_capacity(160);
    let prefix: String = (0..95).map(|k| format!("tok_{k:03} ")).collect();
    for i in 0..80usize {
        diff_lines_base.push(workspace::DiffLine {
            kind: workspace::DiffKind::Del,
            old: Some(i as u32 + 1),
            new: None,
            text: format!("let alpha_{i} = old_start_{i}({prefix} old_end_{i});"),
            raw_hunk: None,
            highlights: Vec::new(),
            no_newline: false,
            crlf: false,
        });
        diff_lines_base.push(workspace::DiffLine {
            kind: workspace::DiffKind::Add,
            old: None,
            new: Some(i as u32 + 1),
            text: format!("let alpha_{i} = new_start_{i}({prefix} new_end_{i});"),
            raw_hunk: None,
            highlights: Vec::new(),
            no_newline: false,
            crlf: false,
        });
    }
    let mut wdiff_samples = Vec::new();
    let mut wdiff_total_hl = 0usize;
    for _ in 0..7 {
        let mut work = diff_lines_base.clone();
        let t0 = Instant::now();
        workspace::apply_word_diffs(&mut work);
        wdiff_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        wdiff_total_hl = work.iter().map(|l| l.highlights.len()).sum();
    }
    assert_eq!(wdiff_total_hl, 320);

    // 4. ToolFacts::read extraction across 240 rich tool calls.
    let big_old = "    let old_line = compute_value(x, y, z);\n".repeat(45);
    let big_new = "    let new_line = compute_fast(x, y, z);\n".repeat(60);
    let tool_inputs: Vec<(&'static str, String)> = (0..240usize)
        .map(|i| match i % 4 {
            0 => (
                "Edit",
                serde_json::json!({
                    "file_path": format!("src/app/file_{i}.rs"),
                    "old_string": big_old,
                    "new_string": big_new,
                })
                .to_string(),
            ),
            1 => (
                "MultiEdit",
                serde_json::json!({
                    "file_path": format!("src/swarm/m_{i}.rs"),
                    "edits": [
                        {"old_string": "a\nb\nc", "new_string": "x\ny\nz\nw"},
                        {"old_string": big_old, "new_string": big_new},
                    ],
                })
                .to_string(),
            ),
            2 => (
                "Write",
                serde_json::json!({
                    "file_path": format!("src/gen_{i}.rs"),
                    "content": big_new,
                })
                .to_string(),
            ),
            _ => (
                "TodoWrite",
                serde_json::json!({
                    "todos": [
                        {"content": "Step 1", "status": "completed"},
                        {"content": "Step 2", "status": "in_progress"},
                        {"content": "Step 3", "status": "pending"},
                    ]
                })
                .to_string(),
            ),
        })
        .collect();
    let mut tf_samples = Vec::new();
    let mut tf_sum = 0usize;
    for _ in 0..9 {
        let t0 = Instant::now();
        let mut s = 0usize;
        for (n, inp) in &tool_inputs {
            let f = ToolFacts::read(n, inp);
            s += f.files.len() + f.summary.len() + f.stats.map_or(0, |(a, d)| a + d);
        }
        tf_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        tf_sum = s;
    }
    assert!(tf_sum > 0);

    // 5. Swarm 10,000-post board ready time + idle Board::read_from(head) poll.
    let tmp_board = crate::util::TestDir::new("bench50x-board");
    let board_file = crate::swarm::board::Board::at(tmp_board.path());
    for i in 0..1000usize {
        let msg = format!(
            "@{} step {i}: checked `parse_line` in src/parser{i}.rs, see #{}.",
            if i % 2 == 0 { "writer" } else { "backend" },
            i / 2 + 1
        );
        board_file
            .append(crate::swarm::board::Entry::post(
                if i % 2 == 0 { "backend" } else { "writer" },
                &msg,
                Vec::new(),
            ))
            .unwrap();
    }
    let head_off = board_file.read_from(0).unwrap().offset;
    let t_poll0 = Instant::now();
    for _ in 0..200 {
        assert!(board_file.read_from(head_off).unwrap().entries.is_empty());
    }
    let board_idle_us = t_poll0.elapsed().as_secs_f64() * 1e6 / 200.0;
    let board_ready_us = crate::app::swarm_panel::tests::bench_board_10k_ready_us();

    // 6. Store steady-state save_sharded_with_header_hash check across 200 unchanged sessions.
    let tmp_save = crate::util::TestDir::new("bench50x-store");
    let state_path = tmp_save.join("state.json");
    let mut revs = std::collections::HashMap::new();
    let mut hdr = None;
    let mut buf = Vec::with_capacity(4096);
    store::save_sharded_with_header_hash(
        &state_path,
        &app_search.store,
        &mut revs,
        &mut hdr,
        &mut buf,
    )
    .unwrap();
    let mut save_samples = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        for _ in 0..50 {
            store::save_sharded_with_header_hash(
                &state_path,
                &app_search.store,
                &mut revs,
                &mut hdr,
                &mut buf,
            )
            .unwrap();
        }
        save_samples.push(t0.elapsed().as_secs_f64() * 1e6);
    }

    let report = serde_json::json!({
        "sidebar_search_us": median_us(search_samples),
        "mention_rank_10k_us": median_us(mention_samples),
        "word_diff_80_pairs_us": median_us(wdiff_samples),
        "tool_facts_240_us": median_us(tf_samples),
        "board_10k_ready_us": board_ready_us,
        "board_idle_poll_us": board_idle_us,
        "store_unchanged_50x_us": median_us(save_samples),
    });
    println!("BENCH_50X_JSON={}", report);
    if let Ok(out) = std::env::var("SLIM_BENCH_OUT") {
        std::fs::write(out, serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
    }
}

#[test]
fn subagents_panel_12_entries_and_streaming_markdown_stays_fast() {
    let dir = crate::util::TestDir::new("perf-subagents-12");
    let mut st = Store::default();
    let pid = st.add_project(
        "p",
        dir.path().to_path_buf(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let sid = st.add_session(pid);
    st.selected_session = Some(sid);
    st.session_mut(sid).unwrap().agent_session = Some("perf-sub-12".into());
    let mut app = App::new(st, None, None);

    let mut subs = Vec::with_capacity(12);
    let base_md = "## Análise do módulo\n\n- Verificado `src/app/run.rs` e `src/slim/pool.rs`\n- Nenhum bloqueio encontrado no caminho quente.\n\n".repeat(30);
    for i in 0..12usize {
        let status = match i {
            0..=3 => crate::slim::SubagentStatus::Running,
            4..=9 => crate::slim::SubagentStatus::Completed,
            _ => crate::slim::SubagentStatus::Failed,
        };
        subs.push(crate::slim::SubagentInfo {
            id: format!("sa-{i}"),
            role: format!("Trabalhador {i}: auditar camada de dados"),
            prompt_summary: "Analisar concorrência e memória".into(),
            mode: slim_core::OperatingMode::Auto,
            status,
            activity: "executando verificação".into(),
            steps: (0..8)
                .map(|k| crate::slim::SubagentStep {
                    id: format!("st-{k}"),
                    name: "read".into(),
                    target: format!("src/mod_{k}.rs"),
                    running: i < 4 && k == 7,
                    is_error: i >= 10 && k == 7,
                    duration_ms: 120,
                    preview: String::new(),
                    started_elapsed_ms: k as u64 * 200,
                })
                .collect(),
            live_text: if i == 0 {
                base_md.clone()
            } else {
                String::new()
            },
            thinking: false,
            live_thinking: String::new(),
            result: (4..10)
                .contains(&i)
                .then(|| "Resumo concluído sem erros.".into()),
            error: (i >= 10).then(|| "timeout ao executar comando".into()),
            elapsed_ms: (i as u64 + 1) * 4_500,
            input_tokens: 12_000,
            output_tokens: 1_500,
            cache_read_tokens: 9_000,
            cache_write_tokens: 1_000,
            provider: None,
            model: Some("anthropic/claude-sonnet-4".into()),
            model_tier: Default::default(),
            worktree_path: (i % 3 == 0).then(|| format!("/tmp/wt-{i}")),
            pending_steers: 0,
            queued_messages: 0,
            uncached_input_tokens: 2_000,
            reasoning_tokens: 0,
            turns_used: 3,
            max_turns: 40,
            total_steps: 8,
            update_seq: 10 + i as u64,
            tool_call_id: Some(format!("tc-{i}")),
        });
    }
    crate::slim::demo_live_subagents(dir.path(), "perf-sub-12", subs.clone());

    let ctx = crate::app::tests::headless();
    // Aquecimento + medição de 15 quadros da aba de subagentes.
    let mut tab_samples = Vec::new();
    for frame in 0..16usize {
        let t0 = Instant::now();
        let _ = crate::app::tests::run_frame(&ctx, 0.05 + frame as f64 * 0.016, |ui| {
            app.subagents_tab(ui);
        });
        if frame > 0 {
            tab_samples.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    tab_samples.sort_by(|a, b| a.total_cmp(b));
    let tab_median_ms = tab_samples[tab_samples.len() / 2];

    // Medição do detalhe com streaming incremental (acrescentando tokens a cada quadro).
    app.subagent_ui.focus = Some((sid, "sa-0".into()));
    let mut detail_samples = Vec::new();
    for frame in 0..16usize {
        subs[0].live_text.push_str(" mais texto em stream");
        subs[0].update_seq += 1;
        crate::slim::demo_live_subagents(dir.path(), "perf-sub-12", subs.clone());
        let t0 = Instant::now();
        let _ = crate::app::tests::run_frame(&ctx, 1.0 + frame as f64 * 0.016, |ui| {
            assert!(app.subagent_detail_view(ui, sid));
        });
        if frame > 0 {
            detail_samples.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    detail_samples.sort_by(|a, b| a.total_cmp(b));
    let detail_median_ms = detail_samples[detail_samples.len() / 2];
    crate::slim::demo_live_subagents(dir.path(), "perf-sub-12", Vec::new());

    assert!(
        tab_median_ms < 50.0,
        "subagents_tab (12 entries) too slow in debug: {tab_median_ms:.2}ms"
    );
    assert!(
        detail_median_ms < 80.0,
        "subagent_detail_view streaming markdown too slow in debug: {detail_median_ms:.2}ms"
    );
}
