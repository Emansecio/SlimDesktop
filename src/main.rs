#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agent;
mod app;
mod awake;
mod backdrop;
mod fmt;
mod project_hub;
mod skills;
mod slim;
mod store;
mod swarm;
mod terminal;
mod text_util;
mod theme;
mod util;
mod watchdog;
mod workspace;

use agent::{AgentKind, Autonomy};
use app::App;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use store::{Msg, Store};

enum Mode {
    Normal,
    Screenshot {
        out: PathBuf,
    },
    SelfTest {
        out: PathBuf,
    },
    /// Servidor MCP do quadro de um swarm para um agente (o app o inicia; não abre janela).
    SwarmMcp {
        dir: PathBuf,
        member: String,
    },
    /// Teste real de um swarm no Slim, na pasta `dir` (gasta cota do provedor: só com autorização).
    SwarmLive {
        out: PathBuf,
        dir: PathBuf,
        task: String,
    },
}

fn parse_args() -> Result<Mode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--screenshot" => {
                return args
                    .get(i + 1)
                    .map(|p| Mode::Screenshot {
                        out: PathBuf::from(p),
                    })
                    .ok_or("--screenshot precisa de um arquivo .png".into());
            }
            "--swarm-mcp" => {
                return match (args.get(i + 1), args.get(i + 2)) {
                    (Some(dir), Some(member)) => Ok(Mode::SwarmMcp {
                        dir: PathBuf::from(dir),
                        member: member.clone(),
                    }),
                    _ => Err("--swarm-mcp precisa da pasta do swarm e do nome do agente".into()),
                };
            }
            "--swarm-live" => {
                return match (args.get(i + 1), args.get(i + 2), args.get(i + 3)) {
                    (Some(out), Some(dir), Some(task)) => Ok(Mode::SwarmLive { out: PathBuf::from(out), dir: PathBuf::from(dir), task: task.clone() }),
                    _ => Err("--swarm-live precisa do arquivo do relatório, da pasta do projeto e da tarefa".into()),
                };
            }
            "--self-test" => {
                return args
                    .get(i + 1)
                    .map(|p| Mode::SelfTest {
                        out: PathBuf::from(p),
                    })
                    .ok_or("--self-test precisa de um arquivo .json".into());
            }
            _ => i += 1,
        }
    }
    Ok(Mode::Normal)
}

fn main() {
    let mode = match parse_args() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    // Um sinal de fim (kill, logout, o sistema desligando) não roda os `Drop` que encerram os
    // processos das ferramentas e os jobs em segundo plano, cada um no próprio grupo: como o Slim
    // no terminal, eles morrem antes do app.
    slim_core::process::install_termination_cleanup();
    // Aberto pelo Finder, o app herda o ambiente mínimo do launchd: um PATH curto (sem Homebrew,
    // nvm, pyenv) e nada do que a pessoa define no shell. O Slim lê dele as chaves dos provedores,
    // os `SLIM_*` e as variáveis que o MCP interpola, e os comandos do agente rodam com
    // `bash --noprofile --norc` herdando o ambiente do processo: vale o do shell de login, como no
    // terminal, e as pastas onde os instaladores põem programas. O servidor do quadro (aberto
    // pelo Slim a cada agente) já herda o ambiente certo do app.
    // A leitura das conversas salvas não depende do ambiente do shell: roda enquanto ele responde,
    // e a partida custa o maior dos dois em vez da soma.
    let preload = matches!(mode, Mode::Normal).then(|| {
        let path = store::data_dir().join("state.json");
        std::thread::spawn(move || {
            let loaded = store::load(&path);
            (path, loaded)
        })
    });
    let login = match mode {
        Mode::SwarmMcp { .. } => None,
        #[cfg(unix)]
        _ => agent::login_shell_env(std::time::Duration::from_secs(3)),
        #[cfg(not(unix))]
        _ => None,
    };
    let path = agent::merged_path(
        login.as_deref().and_then(agent::login_path),
        std::env::var_os("PATH").as_deref(),
        &agent::extra_path_dirs(),
    );
    // Termina antes do primeiro `set_var`: nenhuma outra thread do app pode estar viva nele.
    let preload = preload.and_then(|t| t.join().ok());
    // SAFETY: antes de qualquer outra thread do app existir; a leitura do shell de login, se ainda
    // estiver viva, só lê o pipe e não toca no ambiente. `set_var` só é perigoso com outra thread
    // lendo ou mudando o ambiente ao mesmo tempo.
    unsafe { std::env::set_var("PATH", path) };
    // O que o app ainda não tem vem do shell (o que já veio, como HOME, fica). Sem log: há segredos.
    for (name, value) in
        agent::login_vars_to_set(login.unwrap_or_default(), |k| std::env::var_os(k).is_some())
    {
        // SAFETY: como acima.
        unsafe { std::env::set_var(name, value) };
    }
    // Sem idioma no ambiente, os programas caem no "C" e quebram acentos na saída.
    if std::env::var_os("LANG").is_none() && std::env::var_os("LC_ALL").is_none() {
        // SAFETY: como acima.
        unsafe { std::env::set_var("LANG", "en_US.UTF-8") };
    }
    if let Mode::SwarmMcp { dir, member } = &mode {
        // Fala JSON-RPC pela entrada e saída padrão até o agente fechar a conexão.
        let mut tools = swarm::tools::MemberTools::open(dir.clone(), member);
        let stdin = std::io::stdin();
        let code = match swarm::mcp::serve(stdin.lock(), std::io::stdout().lock(), &mut tools) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("slim-swarm: {e}");
                1
            }
        };
        std::process::exit(code);
    }
    let automated = !matches!(mode, Mode::Normal);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Slim Desktop")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([900.0, 560.0])
        .with_drag_and_drop(true);
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    #[cfg(target_os = "macos")]
    {
        // Barra de título transparente por cima do conteúdo: os botões da janela ficam sobre a sidebar.
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    if automated {
        // Checagens automáticas não roubam o foco de quem está usando o computador.
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if automated {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    let result = eframe::run_native(
        "Slim Desktop",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx, &theme::LIGHT);
            // Os agentes acordam a tela quando mandam algo, em vez de ela conferir a cada 80 ms.
            let waker = cc.egui_ctx.clone();
            agent::set_waker(move || waker.request_repaint());
            let shell: Box<dyn eframe::App> = match mode {
                // Já saiu antes de abrir a janela.
                Mode::SwarmMcp { .. } => unreachable!("o servidor do swarm não abre janela"),
                Mode::Normal => {
                    let path = store::data_dir().join("state.json");
                    // O que foi lido antes só vale se o ambiente do shell não mudou a pasta de dados.
                    let (mut st, outcome) = match preload {
                        Some((early, loaded)) if early == path => loaded,
                        _ => store::load(&path),
                    };
                    // Os dois rodam sempre: `|` não pula o segundo quando o primeiro já mudou algo.
                    let bootstrapped =
                        app::mcp::ensure_chrome_devtools_mcp_global(&mut st.settings)
                            | skills::ensure_agent_browser(&mut st.settings);
                    let notice = match outcome {
                        store::LoadOutcome::Recovered(b) => Some(format!(
                            "Os dados salvos estavam ilegíveis; guardei uma cópia em {}.",
                            b.display()
                        )),
                        _ => None,
                    };
                    let mut app = App::new(st, Some(path), notice);
                    if bootstrapped {
                        app.mark_dirty();
                    }
                    app.prewarm_selected();
                    Box::new(Shell::new(app, None))
                }
                Mode::Screenshot { out } => {
                    // Só para conferência: SLIM_DESKTOP_SHOT_VIEW=new|settings|panel|code|stall|dialog|error|providers[-login|-key|-loading] mostra outra tela,
                    // SLIM_DESKTOP_SHOT_THEME=light|dark fixa o tema e SLIM_DESKTOP_SHOT_POINTER="x,y" deixa o mouse
                    // parado nesse ponto (para ver o estado "mouse em cima").
                    let view = std::env::var("SLIM_DESKTOP_SHOT_VIEW").unwrap_or_default();
                    let mut st = demo_store();
                    match std::env::var("SLIM_DESKTOP_SHOT_THEME").as_deref() {
                        Ok("light") => st.settings.theme = store::ThemePref::Light,
                        Ok("dark") => st.settings.theme = store::ThemePref::Dark,
                        _ => {}
                    }
                    if let Ok(bg) = std::env::var("SLIM_DESKTOP_SHOT_BACKDROP")
                        && !bg.trim().is_empty()
                    {
                        st.settings.backdrop.id = bg.trim().to_string();
                    }
                    match std::env::var("SLIM_DESKTOP_SHOT_BACKDROP_SCOPE").as_deref() {
                        Ok("new") => {
                            st.settings.backdrop.scope = store::BackdropScope::NewSessionOnly
                        }
                        Ok("all") => st.settings.backdrop.scope = store::BackdropScope::Everywhere,
                        _ => {}
                    }
                    let pointer = std::env::var("SLIM_DESKTOP_SHOT_POINTER")
                        .ok()
                        .and_then(|v| parse_point(&v));
                    match view.as_str() {
                        "new" => st.selected_session = None,
                        "empty" => {
                            st.projects.clear();
                            st.sessions.clear();
                            st.selected_session = None;
                        }
                        "panel" => st.settings.show_workspace = true,
                        // A sidebar recolhida: só o trilho com os pontos dos projetos.
                        "rail" => st.settings.sidebar_collapsed = true,
                        // A conversa com seis turnos: os três mais antigos aparecem recolhidos.
                        "turns" => {
                            if let Some(s) = st
                                .sessions
                                .iter_mut()
                                .find(|s| Some(s.id) == st.selected_session)
                            {
                                let s = std::sync::Arc::make_mut(s);
                                let turn = std::mem::take(&mut s.messages);
                                for _ in 0..3 {
                                    s.messages.extend(turn.iter().cloned());
                                }
                                for ask in ["Qual arquivo guarda a escolha?", "E no primeiro uso?"]
                                {
                                    s.messages.push(Msg::User {
                                        text: ask.into(),
                                        at_ms: store::now_ms(),
                                        model: "GPT-5.6 Sol".into(),
                                    });
                                    s.messages.push(Msg::Assistant { text: "Fica em `settings.json`; sem escolha salva, segue o sistema.".into() });
                                }
                                s.messages.extend(turn);
                            }
                        }
                        // O projeto no modo Código: um programa, as chamadas que ele fez e um que falhou.
                        "code" => code_mode_demo(&mut st),
                        // A sessão aberta termina num erro do provedor (o cartão de erro).
                        "error" => {
                            if let Some(s) = st
                                .sessions
                                .iter_mut()
                                .find(|s| Some(s.id) == st.selected_session)
                            {
                                let text = "provider error: tools.2.custom.input_schema: input_schema does not support oneOf, allOf, or anyOf at the top level\nTask remains pending verification; this run did not confirm completion.".to_string();
                                std::sync::Arc::make_mut(s)
                                    .messages
                                    .push(store::Msg::Status {
                                        text,
                                        is_error: true,
                                        at_ms: store::now_ms() - 4 * 3_600_000,
                                    });
                            }
                        }
                        _ => {}
                    }
                    let mut app = App::new(st, None, None);
                    app.set_backdrop_fixed_time(Some(5.0));
                    app.use_demo_accounts();
                    match view.as_str() {
                        "settings" => app.open_settings(),
                        v if v.starts_with("settings-") => {
                            app.demo_settings(&v["settings-".len()..])
                        }
                        v if v.starts_with("providers") => app.demo_providers(v),
                        "dialog" => app.open_new_project(),
                        "find" | "search" | "search-filter" | "ask" | "question" | "context"
                        | "plan" | "plan-open" | "terminal" | "terminal-empty" | "jobs"
                        | "jobs-many" => app.demo_view(&view),
                        v if v.starts_with("subagents") => app.demo_subagents(v),
                        // swarm-board|agents|graph|replay|summary|data|footer: o painel do swarm com um swarm de exemplo.
                        v if v.starts_with("swarm-") => {
                            let root = std::env::temp_dir()
                                .join(format!("slim-desktop-shot-swarm-{}", std::process::id()));
                            if app.demo_swarm(root, &v["swarm-".len()..]).is_none() {
                                eprintln!("não consegui montar o swarm de exemplo");
                            }
                        }
                        "toast" => {
                            app.toast("Mensagem na fila: vai para o agente quando ele terminar.");
                            app.toast_with("Conectado: OpenAI Codex", app::ToastIcon::Ok, None);
                        }
                        _ => {}
                    }
                    #[cfg(unix)]
                    if view == "stall" || view == "subagents-waiting" {
                        app.demo_stall();
                    }
                    // SLIM_DESKTOP_SHOT_SCROLL=px rola a área sob o ponteiro para baixo antes da foto.
                    let scroll = env_parse("SLIM_DESKTOP_SHOT_SCROLL", 0.0f32);
                    let scroll = if scroll.is_finite() && scroll > 0.0 {
                        scroll
                    } else {
                        0.0
                    };
                    // SLIM_DESKTOP_SHOT_CLICK="x,y;r:x,y" clica nesses pontos, em ordem, antes da foto ("r:" = botão direito).
                    let clicks = std::env::var("SLIM_DESKTOP_SHOT_CLICK")
                        .map(|v| parse_clicks(&v))
                        .unwrap_or_default();
                    let mut shell = Shell::new(
                        app,
                        Some(Auto::new(AutoKind::Shot {
                            out,
                            requested: false,
                        })),
                    );
                    shell.pointer = pointer;
                    shell.scroll = scroll;
                    shell.clicks = clicks;
                    Box::new(shell)
                }
                Mode::SwarmLive { out, dir, task } => {
                    let mut st = Store::default();
                    let p =
                        st.add_project("swarm-live", dir.clone(), AgentKind::Slim, Autonomy::Edit);
                    // Sem SLIM_SWARM_MODEL, o modelo padrão do provedor em uso no Slim.
                    if let (Some(pr), Ok(model)) =
                        (st.project_mut(p), std::env::var("SLIM_SWARM_MODEL"))
                    {
                        pr.model = model;
                    }
                    let sid = st.add_session(p);
                    st.selected_session = Some(sid);
                    let mut app = App::new(st, None, None);
                    // Teto em tokens (entrada mais saída de todos os agentes).
                    let budget = env_parse("SLIM_SWARM_BUDGET", 2_000_000u64);
                    let minutes = env_parse("SLIM_SWARM_MINUTES", 20u64);
                    let live = Live {
                        out,
                        sid,
                        started: std::time::Instant::now(),
                        limit: std::time::Duration::from_secs(minutes * 60),
                        quiet_since: None,
                        refused: Vec::new(),
                        budget,
                        finished: false,
                        painted: 0,
                        hidden_ticks: 0,
                    };
                    if let Err(e) = app.swarm_live_start(dir.join(".swarms"), sid, &task, budget) {
                        eprintln!("swarm-live: {e}");
                        std::process::exit(1);
                    }
                    Box::new(Shell::new(app, Some(Auto::new(AutoKind::Live(live)))))
                }
                Mode::SelfTest { out } => {
                    let (st, dir, ids) = self_test_store();
                    let mut app = App::new(st, None, None);
                    app.set_backdrop_fixed_time(Some(5.0));
                    app.use_demo_accounts();
                    let t = TestState {
                        project: ids.0,
                        session_a: ids.1,
                        session_b: ids.2,
                        ..Default::default()
                    };
                    Box::new(Shell::new(
                        app,
                        Some(Auto::new(AutoKind::Test { out, dir, t })),
                    ))
                }
            };
            Ok(shell)
        }),
    );
    if let Err(e) = result {
        eprintln!("Não consegui abrir a janela: {e}");
        std::process::exit(1);
    }
}

struct Shell {
    app: App,
    auto: Option<Auto>,
    /// Onde o mouse fica parado na foto de conferência (SLIM_DESKTOP_SHOT_POINTER).
    pointer: Option<egui::Pos2>,
    /// Quanto ainda falta rolar (px) no modo de foto.
    scroll: f32,
    /// Cliques a dar antes da foto (ponto, botão direito?).
    clicks: Vec<(egui::Pos2, bool)>,
    /// Quadros já desenhados (marca a hora de cada clique).
    tick: u32,
}

impl Shell {
    fn new(app: App, auto: Option<Auto>) -> Self {
        Shell {
            app,
            auto,
            pointer: None,
            scroll: 0.0,
            clicks: Vec::new(),
            tick: 0,
        }
    }
}

fn env_parse<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<T>().ok())
        .unwrap_or(default)
}

/// Primeiro clique no quadro 40; os seguintes a cada 25 quadros (a foto sai no 120).
const CLICK_START: u32 = 40;
const CLICK_EVERY: u32 = 25;

/// "x,y;r:x,y": pontos separados por ";", com "r:" na frente para o botão direito. Ignora os inválidos.
fn parse_clicks(v: &str) -> Vec<(egui::Pos2, bool)> {
    v.split(';')
        .filter_map(|part| {
            let part = part.trim();
            let (secondary, point) = match part.strip_prefix("r:") {
                Some(rest) => (true, rest),
                None => (false, part),
            };
            parse_point(point).map(|p| (p, secondary))
        })
        .collect()
}

/// "x,y" em pontos da janela; None se não forem dois números finitos.
fn parse_point(v: &str) -> Option<egui::Pos2> {
    let (x, y) = v.split_once(',')?;
    let (x, y) = (x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?);
    (x.is_finite() && y.is_finite()).then(|| egui::pos2(x, y))
}

impl eframe::App for Shell {
    /// Fundo da janela por baixo dos painéis: a cor da página. O padrão do eframe (cinza-escuro
    /// translúcido) aparecia no fio de 1 px entre a conversa e o painel do projeto, que nenhum
    /// painel pinta; no tema claro o divisor saía preto.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    /// Roda antes de cada `ui` e também com a janela coberta ou minimizada (aí sem `ui`).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Fechar com comandos em segundo plano rodando pede confirmação (os modos automáticos
        // fecham sozinhos, sem perguntar).
        if self.auto.is_none() {
            self.app.guard_close(ctx);
        }
        self.app.background(ctx);
        if let Some(a) = &mut self.auto
            && a.paintless()
        {
            a.step(&mut self.app, ctx);
            // Sem tela para acompanhar: confere algumas vezes por segundo, sem girar em falso.
            ctx.request_repaint_after(LIVE_TICK);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.frame(ui);
        if let Some(Auto {
            kind: AutoKind::Live(l),
            ..
        }) = &mut self.auto
        {
            l.painted += 1;
        }
        if let Some(a) = &mut self.auto
            && !a.paintless()
        {
            a.step(&mut self.app, ui.ctx());
            ui.ctx().request_repaint();
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // ⇧Tab no campo de mensagem troca o modo: sai daqui antes de o egui usá-lo para mudar o foco.
        if ctx.memory(|m| m.has_focus(app::composer_id())) {
            let before = raw_input.events.len();
            raw_input.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if modifiers.shift_only()));
            if raw_input.events.len() != before {
                self.app.cycle_mode = true;
            }
        }
        self.tick += 1;
        // Enquanto há cliques a dar, o mouse fica no ponto do clique da vez; depois, no ponto pedido.
        let due = self
            .tick
            .checked_sub(CLICK_START)
            .map(|t| ((t / CLICK_EVERY) as usize, t % CLICK_EVERY));
        let clicking = match due {
            Some((i, phase)) if i < self.clicks.len() => Some((self.clicks[i], phase)),
            None => self.clicks.first().map(|c| (*c, u32::MAX)),
            _ => None,
        };
        if let Some(((pos, secondary), phase)) = clicking {
            raw_input.events.push(egui::Event::PointerMoved(pos));
            let button = if secondary {
                egui::PointerButton::Secondary
            } else {
                egui::PointerButton::Primary
            };
            if phase == 2 || phase == 4 {
                raw_input.events.push(egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: phase == 2,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        } else if let Some(pos) = self.pointer.or(self.clicks.last().map(|c| c.0)) {
            raw_input.events.push(egui::Event::PointerMoved(pos));
            if self.scroll > 0.0 {
                let step = self.scroll.min(60.0);
                self.scroll -= step;
                raw_input.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -step),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
            }
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            self.app.destroy_gl(gl);
        }
        agent::stop_all_blocking(
            self.app
                .runs
                .values()
                .chain(self.app.closing.values().map(|(h, _)| h)),
        );
        // Os motores vivos das conversas (jobs em segundo plano, servidores MCP, LSP) fecham junto.
        // Algum não fechou a tempo: os processos das ferramentas dele não ficam rodando sem o app.
        if !slim::shutdown_engines(std::time::Instant::now() + agent::STOP_GRACE) {
            slim_core::process::kill_live_process_groups();
        }
        if self.auto.is_none() {
            self.app.save_now();
        }
    }
}

// ---------- modos automáticos ----------

struct Auto {
    frame: u32,
    kind: AutoKind,
    shot_done: Arc<AtomicBool>,
    shot_err: Arc<Mutex<Option<String>>>,
}

enum AutoKind {
    Shot {
        out: PathBuf,
        requested: bool,
    },
    Test {
        out: PathBuf,
        dir: PathBuf,
        t: TestState,
    },
    Live(Live),
}

/// Estado do teste real de swarm.
struct Live {
    out: PathBuf,
    sid: u64,
    started: std::time::Instant,
    limit: std::time::Duration,
    /// Desde quando ninguém trabalha sem o swarm ter terminado (todos esperando um ao outro).
    quiet_since: Option<std::time::Instant>,
    refused: Vec<String>,
    budget: u64,
    finished: bool,
    /// Quantas vezes a tela foi desenhada e quantas voltas rodaram com a janela minimizada
    /// (prova de que o swarm não depende da pintura).
    painted: u32,
    hidden_ticks: u32,
}

/// De quanto em quanto tempo o teste real confere o swarm.
const LIVE_TICK: std::time::Duration = std::time::Duration::from_millis(100);
/// Todos esperando, sem `team done`, por este tempo: o swarm empacou.
const LIVE_QUIET: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Default)]
struct TestState {
    phase: u32,
    steps: Vec<serde_json::Value>,
    session_a: u64,
    session_b: u64,
    project: u64,
    waited: u32,
    written: bool,
}

impl Auto {
    fn new(kind: AutoKind) -> Self {
        Auto {
            frame: 0,
            kind,
            shot_done: Default::default(),
            shot_err: Default::default(),
        }
    }

    /// O passo deste modo não precisa da tela: roda no `logic`, também com a janela escondida.
    /// A foto e o self-test dependem do que foi desenhado e seguem no `ui`.
    fn paintless(&self) -> bool {
        matches!(self.kind, AutoKind::Live(_))
    }

    fn step(&mut self, app: &mut App, ctx: &egui::Context) {
        self.frame += 1;
        match &mut self.kind {
            AutoKind::Shot { out, requested } => {
                // Telas paradas não pedem quadros novos; a captura conta quadros, então pede ela mesma.
                ctx.request_repaint();
                if self.frame >= 120 && !*requested {
                    *requested = true;
                    let out = out.clone();
                    let done = self.shot_done.clone();
                    let err = self.shot_err.clone();
                    let c2 = ctx.clone();
                    ctx.request_screenshot(move |img| {
                        if let Err(e) = save_png(&out, &img) {
                            *err.lock().unwrap() = Some(e);
                        }
                        done.store(true, Ordering::SeqCst);
                        c2.request_repaint();
                    });
                }
                if self.shot_done.load(Ordering::SeqCst) {
                    if let Some(e) = self.shot_err.lock().unwrap().take() {
                        eprintln!("Não consegui salvar a imagem: {e}");
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if self.frame > 1200 {
                    eprintln!("A imagem não chegou a tempo.");
                    std::process::exit(1);
                }
            }
            AutoKind::Test { out, dir, t } => {
                if !t.written && run_self_test(app, t) {
                    t.written = true;
                    let all = t.steps.iter().all(|s| s["passed"] == true);
                    let json = serde_json::json!({ "version": 1, "steps": t.steps });
                    write_json(out, &json, "o resultado");
                    let _ = std::fs::remove_dir_all(&*dir);
                    println!(
                        "self-test: {}",
                        if all { "tudo passou" } else { "há falhas" }
                    );
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if self.frame > 3000 {
                    std::process::exit(1);
                }
            }
            AutoKind::Live(l) => {
                if l.finished {
                    return;
                }
                // SLIM_SWARM_HIDDEN=1: roda com a janela minimizada, para provar que o swarm
                // não depende de a tela ser desenhada.
                if self.frame == 1 && std::env::var("SLIM_SWARM_HIDDEN").is_ok_and(|v| v == "1") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                l.hidden_ticks += ctx.input(|i| i.viewport().minimized == Some(true)) as u32;
                let (done, stopped, busy) = app.swarm_live_tick(l.sid, &mut l.refused);
                l.quiet_since = if busy {
                    None
                } else {
                    l.quiet_since.or(Some(std::time::Instant::now()))
                };
                let quiet = l.quiet_since.is_some_and(|t| t.elapsed() >= LIVE_QUIET);
                let out_of_time = l.started.elapsed() >= l.limit;
                let end = match () {
                    _ if done && !busy => Some("done"),
                    _ if stopped && !busy => Some("stopped"),
                    _ if quiet => Some("stalled"),
                    _ if out_of_time => Some("timeout"),
                    _ => None,
                };
                if let Some(end) = end {
                    app.swarm_live_stop(l.sid);
                    let mut report = app.swarm_live_report(l.sid);
                    report["end"] = end.into();
                    report["seconds"] = l.started.elapsed().as_secs().into();
                    report["budget_requested"] = l.budget.into();
                    report["refused_asks"] = serde_json::json!(l.refused);
                    report["ticks"] = self.frame.into();
                    report["hidden_ticks"] = l.hidden_ticks.into();
                    report["painted_frames"] = l.painted.into();
                    write_json(&l.out, &report, "o relatório");
                    println!(
                        "swarm-live: {end} em {} s, {} tokens",
                        l.started.elapsed().as_secs(),
                        report["tokens"].as_u64().unwrap_or(0)
                    );
                    l.finished = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

/// Uma etapa por quadro; devolve true quando terminou.
fn run_self_test(app: &mut App, t: &mut TestState) -> bool {
    match t.phase {
        // Espera alguns quadros com a tela desenhada.
        0..=4 => t.phase += 1,
        5 => {
            // "move": navegar como uma pessoa: abrir uma sessão, trocar para outra, recolher e abrir o projeto.
            app.select_session(t.session_a);
            t.phase += 1;
        }
        6 => {
            let first = app.store.selected_session;
            app.select_session(t.session_b);
            let switched =
                first == Some(t.session_a) && app.store.selected_session == Some(t.session_b);
            let before = app
                .store
                .project(t.project)
                .map(|p| p.collapsed)
                .unwrap_or_default();
            if let Some(p) = app.store.project_mut(t.project) {
                p.collapsed = !p.collapsed;
            }
            let toggled = app.store.project(t.project).map(|p| p.collapsed) == Some(!before);
            if let Some(p) = app.store.project_mut(t.project) {
                p.collapsed = before;
            }
            let rows = app.drawn.session_rows;
            t.steps.push(serde_json::json!({
                "step": "move",
                "passed": switched && toggled && rows >= 2,
                "detail": format!("abriu a sessão A, trocou para a B ({switched}), recolheu e reabriu o projeto ({toggled}); {rows} sessões na sidebar"),
            }));
            // "act": manda uma mensagem pelo campo de texto para o agente de teste.
            app.composer = "olá agente".into();
            app.submit_composer();
            t.phase += 1;
        }
        7 => {
            t.waited += 1;
            let running = app.runs.contains_key(&t.session_b);
            if !running || t.waited > 600 {
                let s = app.store.session(t.session_b).cloned();
                let (reply, tool, sid) = s
                    .map(|s| {
                        (
                            s.messages.iter().any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: olá agente")),
                            s.messages.iter().any(|m| matches!(m, Msg::Tool { output: Some(o), .. } if o.contains("Cargo.toml"))),
                            s.agent_session == Some("mock-session-1".into()),
                        )
                    })
                    .unwrap_or_default();
                t.steps.push(serde_json::json!({
                    "step": "act",
                    "passed": reply && tool && sid && !running,
                    "detail": format!("mensagem enviada ao agente; resposta recebida: {reply}, ferramenta com resultado: {tool}, conversa retomável: {sid}, em {} quadros", t.waited),
                }));
                t.phase += 1;
            }
        }
        8..=12 => t.phase += 1,
        13 => {
            let d = app.drawn.clone();
            let ok = d.sidebar
                && d.project_rows >= 2
                && d.header
                && d.composer
                && d.messages >= 4
                && d.workspace;
            t.steps.push(serde_json::json!({
                "step": "hud",
                "passed": ok,
                "detail": format!(
                    "sidebar: {}, projetos: {}, sessões: {}, cabeçalho: {}, campo de mensagem: {}, mensagens: {}, painel do projeto: {}",
                    d.sidebar, d.project_rows, d.session_rows, d.header, d.composer, d.messages, d.workspace
                ),
            }));
            t.phase += 1;
            return true;
        }
        _ => return true,
    }
    false
}

pub(crate) fn save_png(out: &std::path::Path, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let [w, h] = img.size;
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(|c| c.to_srgba_unmultiplied())
        .collect();
    writer.write_image_data(&bytes).map_err(|e| e.to_string())
}

const DEMO_MODEL: &str = "GPT-5.6 Sol";

/// Dados de exemplo só para a foto da tela (nada é salvo).
fn demo_store() -> Store {
    let mut st = Store::default();
    let here = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    let p1 = st.add_project(
        "slim-desktop",
        here.clone(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let p2 = st.add_project(
        "site-portfolio",
        here.join("src"),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let p3 = st.add_project(
        "api-estoque",
        std::env::temp_dir(),
        AgentKind::Slim,
        Autonomy::ReadOnly,
    );
    let now = store::now_ms();
    let mk = |st: &mut Store, p: u64, title: &str, ago_min: u64| {
        let id = st.add_session(p);
        let s = st.session_mut(id).unwrap();
        s.title = title.into();
        s.updated_ms = now - ago_min * 60_000;
        id
    };
    let main = mk(&mut st, p1, "Adicionar modo escuro nas configurações", 2);
    mk(&mut st, p1, "Corrigir testes do parser", 95);
    let u = mk(&mut st, p2, "Nova seção de projetos na home", 30);
    st.session_mut(u).unwrap().unread = true;
    mk(&mut st, p2, "Otimizar imagens", 60 * 26);
    mk(&mut st, p3, "Revisar rotas de pedidos", 60 * 50);
    let pin = mk(&mut st, p1, "Plano da versão 1.0", 60 * 5);
    st.session_mut(pin).unwrap().pinned = true;
    let s = st.session_mut(main).unwrap();
    s.messages = vec![
        Msg::User { text: "Adicione um modo escuro na tela de configurações e lembre a escolha.".into(), at_ms: now, model: DEMO_MODEL.into() },
        Msg::Assistant { text: "Vou ver como o tema é aplicado hoje em `src/theme.rs` antes de mexer.".into() },
        Msg::Tool { id: "1".into(), name: "Read".into(), input: "{\"file_path\":\"src/theme.rs\"}".into(), output: Some("…".into()), is_error: false, started_ms: now - 48_000, ended_ms: now - 44_000 },
        Msg::Tool {
            id: "t".into(),
            name: "TodoWrite".into(),
            input: "{\"todos\":[{\"content\":\"Ler como o tema é aplicado\",\"status\":\"completed\"},{\"content\":\"Pôr o seletor nas Configurações\",\"status\":\"in_progress\"},{\"content\":\"Rodar os testes\",\"status\":\"pending\"}]}".into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: now - 43_000,
            ended_ms: now - 42_000,
        },
        Msg::Tool {
            id: "2".into(),
            name: "Edit".into(),
            input: "{\"file_path\":\"src/app.rs\",\"old_string\":\"a\\nb\\nc\",\"new_string\":\"a\\nb\\nc\\nd\\ne\\nf\\ng\\nh\\ni\\nj\\nk\\nl\\nm\\nn\\no\"}".into(),
            output: Some("ok".into()),
            is_error: false,
            started_ms: now - 40_000,
            ended_ms: now - 30_000,
        },
        Msg::Tool { id: "3".into(), name: "Bash".into(), input: "{\"command\":\"cargo test\"}".into(), output: Some("test result: ok. 24 passed".into()), is_error: false, started_ms: now - 20_000, ended_ms: now - 6_000 },
        Msg::Assistant {
            text: "Pronto. O que mudou:\n- Um seletor **Sistema / Claro / Escuro** em Configurações\n- A escolha fica salva e volta quando o app abre\n\n```bash\ncargo test   # 24 testes passaram\n```".into(),
        },
        Msg::Status { text: "Concluído: 18.240 tokens de entrada, 1.120 de saída".into(), is_error: false, at_ms: now - 120_000 },
    ];
    st.selected_session = Some(main);
    st
}

/// A sessão aberta da foto no modo Código: como o Slim projeta um turno com `codemode` (o
/// programa primeiro, depois cada chamada que ele fez, com o verbo da ferramenta chamada).
fn code_mode_demo(st: &mut Store) {
    let Some(sid) = st.selected_session else {
        return;
    };
    let Some(pid) = st.session(sid).map(|s| s.project_id) else {
        return;
    };
    if let Some(pr) = st.project_mut(pid) {
        pr.autonomy = Autonomy::Code;
    }
    let now = store::now_ms();
    let tool = |id: &str,
                name: &str,
                input: &str,
                output: &str,
                is_error: bool,
                from_s: u64,
                to_s: u64| Msg::Tool {
        id: id.into(),
        name: name.into(),
        input: input.into(),
        output: Some(output.into()),
        is_error,
        started_ms: now - from_s * 1000,
        ended_ms: now - to_s * 1000,
    };
    let Some(s) = st.session_mut(sid) else { return };
    s.title = "Trocar o tema sem reiniciar".into();
    s.messages = vec![
        Msg::User { text: "Faça a troca de tema valer na hora, sem reiniciar o app.".into(), at_ms: now - 60_000, model: DEMO_MODEL.into() },
        tool("c1", "codemode", "const [theme, app] = await Promise.all([…", "{\"theme\":\"src/theme.rs\",\"calls\":2}", false, 58, 52),
        tool("c1:1", "read", "{\"path\":\"src/theme.rs\"}", "pub fn apply(ctx: &egui::Context) {", false, 57, 56),
        tool("c1:2", "search", "{\"query\":\"set_visuals\"}", "src/app.rs\n412: ctx.set_visuals(v);", false, 57, 55),
        tool("c1:3", "mcp", "github.search_issues", "[]", false, 56, 54),
        tool("c2", "codemode", "await slim.patch({ path: \"src/app.rs\", edits: […", "codemode failed after 1 tool call(s); stored values and prior tool effects remain, do not replay the cell automatically.\nError: Unexpected identifier 'pathsFound'\n    at eval_script:3:9", true, 50, 49),
        tool("c3", "codemode", "const r = await slim.patch({ path: \"src/app.rs\"…", "null\nconsole:\npatched src/app.rs; 2 edits applied", false, 46, 38),
        tool("c3:1", "patch", "{\"path\":\"src/app.rs\",\"added\":6,\"removed\":2,\"patch\":\"@@ -410,2 +410,6 @@\\n-    ctx.set_visuals(v);\\n-    self.restart = true;\\n+    ctx.set_visuals(v);\\n+    ctx.request_repaint();\\n+    self.theme_changed_at = now;\\n+    // sem reiniciar\\n+    self.dirty = true;\\n+    return;\\n\"}", "ok", false, 45, 44),
        tool("c3:2", "shell", "{\"command\":\"cargo test theme\"}", "test result: ok. 6 passed", false, 44, 39),
        Msg::Assistant { text: "Pronto: a troca de tema agora redesenha a janela na hora (`src/app.rs`), e os 6 testes de tema passam.".into() },
        Msg::Status { text: "Concluído: 9.120 tokens de entrada, 640 de saída".into(), is_error: false, at_ms: now - 30_000 },
    ];
}

/// Projeto temporário com o agente de teste (sem custo, sem rede).
fn self_test_store() -> (Store, PathBuf, (u64, u64, u64)) {
    let dir = std::env::temp_dir().join(format!("slim-desktop-self-test-{}", store::now_ms()));
    let _ = std::fs::create_dir_all(dir.join("src"));
    let _ = std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"teste\"\n");
    let mut st = Store::default();
    let p = st.add_project(
        "projeto-teste",
        dir.clone(),
        AgentKind::Mock,
        Autonomy::Edit,
    );
    let p2 = st.add_project(
        "outro-projeto",
        std::env::temp_dir(),
        AgentKind::Slim,
        Autonomy::Edit,
    );
    let a = st.add_session(p);
    st.session_mut(a).unwrap().title = "Sessão A".into();
    let b = st.add_session(p);
    st.session_mut(b).unwrap().title = "Sessão B".into();
    st.add_session(p2);
    st.settings.show_workspace = true;
    (st, dir, (p, a, b))
}

/// Ícone do aplicativo no Dock e na barra de título, embutido de `assets/icon.png`.
fn app_icon() -> Option<egui::IconData> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(
        include_bytes!("../assets/icon.png").as_slice(),
    ));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some(egui::IconData {
        rgba: buf,
        width: info.width,
        height: info.height,
    })
}

fn write_json(path: &std::path::Path, value: &impl serde::Serialize, err_label: &str) {
    let bytes = serde_json::to_vec_pretty(value).unwrap_or_default();
    if let Err(e) = store::write_atomic(path, &bytes) {
        eprintln!("Não consegui salvar {err_label}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_decodes_valid_rgba() {
        let icon = app_icon().expect("assets/icon.png decodifica em RGBA");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        // A logo: miolo branco e vazio, o anel preto perto da borda do quadrado, o canto transparente.
        let px =
            |x: usize, y: usize| <[u8; 4]>::try_from(&icon.rgba[(y * 256 + x) * 4..][..4]).unwrap();
        assert_eq!(px(128, 128), [255, 255, 255, 255], "miolo vazio");
        let ring_y = 128 - (256.0 * 824.0 / 1024.0 * (0.425 - 0.065 / 2.0)) as usize;
        assert!(
            px(128, ring_y)[..3].iter().all(|&c| c < 40) && px(128, ring_y)[3] == 255,
            "anel preto: {:?}",
            px(128, ring_y)
        );
        assert_eq!(px(0, 0)[3], 0, "canto fora do quadrado");
    }

    #[test]
    fn shot_pointer_parses_two_finite_numbers_only() {
        assert_eq!(parse_point("120, 45.5"), Some(egui::pos2(120.0, 45.5)));
        assert_eq!(parse_point("120"), None);
        assert_eq!(parse_point("a,b"), None);
        assert_eq!(parse_point("1,2,3"), None);
        assert_eq!(parse_point("inf,2"), None);
        assert_eq!(parse_point(""), None);
    }

    /// O conserto da janela escondida: o eframe chama só `logic` nesse caso, e é ele que faz o
    /// app andar (o agente de teste responde sem nenhum `ui`).
    #[test]
    fn logic_alone_runs_the_app() {
        use eframe::App as _;
        let (st, dir, (_, _, sid)) = self_test_store();
        let mut shell = Shell::new(App::new(st, None, None), None);
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        shell.app.send(sid, "olá agente".into());
        let t0 = std::time::Instant::now();
        while shell.app.runs.contains_key(&sid) && t0.elapsed() < std::time::Duration::from_secs(10)
        {
            let _ = ctx.run_logic(
                &egui::RawInput {
                    focused: false,
                    ..Default::default()
                },
                |ctx| shell.logic(ctx, &mut frame),
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let replied = shell
            .app
            .store
            .session(sid)
            .unwrap()
            .messages
            .iter()
            .any(|m| matches!(m, Msg::Assistant { text } if text == "Recebi: olá agente"));
        assert!(
            replied && !shell.app.runs.contains_key(&sid),
            "o turno terminou só com `logic`"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shot_clicks_parse_in_order_and_skip_bad_points() {
        assert_eq!(
            parse_clicks("10,20; r:30,40 ;x;5"),
            vec![
                (egui::pos2(10.0, 20.0), false),
                (egui::pos2(30.0, 40.0), true)
            ]
        );
        assert!(parse_clicks("").is_empty());
    }
}
