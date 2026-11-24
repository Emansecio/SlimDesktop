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
        let mut st = big_store_turns(3, 60);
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
                Msg::Tool { is_error, .. } if k == 200 => *is_error = true,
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
            seen.push((app.chat_scroll_prev.get(&sid).copied(), shown));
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
    for _ in 0..30 {
        step(&mut a, &mut b, Vec::new(), "parado no fim");
    }
    for _ in 0..40 {
        step(&mut a, &mut b, wheel(350.0), "rolando para cima");
    }
    for _ in 0..20 {
        step(&mut a, &mut b, Vec::new(), "parado no meio");
    }
    for k in [egui::Key::ArrowUp, egui::Key::ArrowUp, egui::Key::ArrowDown] {
        step(&mut a, &mut b, key(k), "pedido anterior / próximo");
        for _ in 0..25 {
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
    for k in 0..20 {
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
    for _ in 0..60 {
        step(&mut a, &mut b, wheel(-500.0), "rolando para baixo");
    }
    for _ in 0..10 {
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
