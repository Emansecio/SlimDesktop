#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agent;
mod app;
mod awake;
mod backdrop;
mod fmt;
mod project_hub;
#[cfg(test)]
pub(crate) mod prop_harness;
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

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Help,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShotTheme {
    Light,
    Dark,
}

impl ShotTheme {
    fn parse(raw: &str) -> Result<Option<Self>, String> {
        match raw.trim() {
            "" => Ok(None),
            "light" => Ok(Some(Self::Light)),
            "dark" => Ok(Some(Self::Dark)),
            other => Err(format!(
                "SLIM_DESKTOP_SHOT_THEME inválido: {other:?} (use light ou dark)"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShotView {
    New,
    Empty,
    Panel,
    Rail,
    Turns,
    Code,
    Error,
    Dialog,
    Toast,
    Stall,
    Settings(&'static str),
    Providers(&'static str),
    Demo(&'static str),
    Subagents(&'static str),
    Swarm(&'static str),
}

const SHOT_VIEWS: [(&str, ShotView); 48] = [
    ("new", ShotView::New),
    ("empty", ShotView::Empty),
    ("panel", ShotView::Panel),
    ("panel-changes", ShotView::Demo("panel-changes")),
    ("panel-context", ShotView::Demo("panel-context")),
    ("rail", ShotView::Rail),
    ("turns", ShotView::Turns),
    ("code", ShotView::Code),
    ("error", ShotView::Error),
    ("dialog", ShotView::Dialog),
    ("toast", ShotView::Toast),
    ("stall", ShotView::Stall),
    ("settings", ShotView::Settings("general")),
    ("settings-general", ShotView::Settings("general")),
    ("settings-subagents", ShotView::Settings("subagents")),
    ("settings-backdrop", ShotView::Settings("backdrop")),
    ("settings-shortcuts", ShotView::Settings("shortcuts")),
    ("settings-providers", ShotView::Settings("providers")),
    ("settings-mcp", ShotView::Settings("mcp")),
    ("settings-projects", ShotView::Settings("projects")),
    ("settings-about", ShotView::Settings("about")),
    ("providers", ShotView::Providers("providers")),
    ("providers-login", ShotView::Providers("providers-login")),
    ("providers-key", ShotView::Providers("providers-key")),
    (
        "providers-loading",
        ShotView::Providers("providers-loading"),
    ),
    ("find", ShotView::Demo("find")),
    ("search", ShotView::Demo("search")),
    ("search-filter", ShotView::Demo("search-filter")),
    ("ask", ShotView::Demo("ask")),
    ("question", ShotView::Demo("question")),
    ("context", ShotView::Demo("context")),
    ("plan", ShotView::Demo("plan")),
    ("plan-open", ShotView::Demo("plan-open")),
    ("terminal", ShotView::Demo("terminal")),
    ("terminal-empty", ShotView::Demo("terminal-empty")),
    ("jobs", ShotView::Demo("jobs")),
    ("jobs-many", ShotView::Demo("jobs-many")),
    ("subagents", ShotView::Subagents("subagents")),
    (
        "subagents-selected",
        ShotView::Subagents("subagents-selected"),
    ),
    (
        "subagents-waiting",
        ShotView::Subagents("subagents-waiting"),
    ),
    ("swarm-board", ShotView::Swarm("board")),
    ("swarm-agents", ShotView::Swarm("agents")),
    ("swarm-graph", ShotView::Swarm("graph")),
    ("swarm-replay", ShotView::Swarm("replay")),
    ("swarm-summary", ShotView::Swarm("summary")),
    ("swarm-data", ShotView::Swarm("data")),
    ("swarm-footer", ShotView::Swarm("footer")),
    ("swarm-closed", ShotView::Swarm("closed")),
];

impl ShotView {
    const ALL_NAMES: [&'static str; 48] = {
        let mut out = [""; 48];
        let mut i = 0;
        while i < SHOT_VIEWS.len() {
            out[i] = SHOT_VIEWS[i].0;
            i += 1;
        }
        out
    };

    fn parse(raw: &str) -> Result<Option<Self>, String> {
        let v = raw.trim();
        if v.is_empty() {
            return Ok(None);
        }
        SHOT_VIEWS
            .iter()
            .find(|(name, _)| *name == v)
            .map(|(_, view)| Some(*view))
            .ok_or_else(|| {
                format!(
                    "SLIM_DESKTOP_SHOT_VIEW inválido: {v:?}\nValores aceitos: {}",
                    Self::ALL_NAMES.join(", ")
                )
            })
    }
}

fn cli_help() -> String {
    format!(
        "Uso: slim-desktop [OPÇÃO]\n\
         \n\
         Opções:\n\
         \x20 -h, --help                         Mostra esta ajuda\n\
         \x20 --screenshot <arquivo.png>         Renderiza uma captura de conferência\n\
         \x20 --self-test <arquivo.json>         Executa o autoteste da interface\n\
         \x20 --swarm-mcp <pasta> <agente>       Inicia o servidor MCP stdio do swarm\n\
         \x20 --swarm-live <out.json> <dir> <t>  Executa um swarm real no Slim\n\
         \n\
         Variáveis para --screenshot:\n\
         \x20 SLIM_DESKTOP_SHOT_THEME            light | dark\n\
         \x20 SLIM_DESKTOP_SHOT_VIEW             {}\n\
         \x20 SLIM_DESKTOP_SHOT_BACKDROP         id do papel de parede\n\
         \x20 SLIM_DESKTOP_SHOT_BACKDROP_SCOPE   new | all\n\
         \x20 SLIM_DESKTOP_SHOT_POINTER          \"x,y\"\n\
         \x20 SLIM_DESKTOP_SHOT_SCROLL           pontos de rolagem (> 0)\n\
         \x20 SLIM_DESKTOP_SHOT_CLICK            \"x,y;r:x,y\" (r: botão direito)\n",
        ShotView::ALL_NAMES.join("|")
    )
}

fn parse_args() -> Result<Mode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_args_from(&args)
}

fn parse_args_from(args: &[String]) -> Result<Mode, String> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(Mode::Help),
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

fn prepare_normal_launch(
    path: PathBuf,
    st: &mut store::Store,
    outcome: store::LoadOutcome,
) -> (Option<PathBuf>, Option<String>, bool) {
    match outcome {
        store::LoadOutcome::ReadError(err) => (
            None,
            Some(format!(
                "Não foi possível ler {} ({err}). Salvamento automático desativado para proteger suas sessões.",
                path.display()
            )),
            false,
        ),
        store::LoadOutcome::Recovered(b) => {
            // Os dois rodam sempre: `|` não pula o segundo quando o primeiro já mudou algo.
            let bootstrapped = app::mcp::ensure_chrome_devtools_mcp_global(&mut st.settings)
                | skills::ensure_agent_browser(&mut st.settings);
            (
                Some(path),
                Some(format!(
                    "Os dados salvos estavam ilegíveis; guardei uma cópia em {}.",
                    b.display()
                )),
                bootstrapped,
            )
        }
        store::LoadOutcome::Fresh | store::LoadOutcome::Loaded => {
            let bootstrapped = app::mcp::ensure_chrome_devtools_mcp_global(&mut st.settings)
                | skills::ensure_agent_browser(&mut st.settings);
            (Some(path), None, bootstrapped)
        }
    }
}

fn unwrap_or_exit<T, E: std::fmt::Display>(res: Result<T, E>, code: i32) -> T {
    match res {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(code);
        }
    }
}

fn main() {
    let mode = unwrap_or_exit(parse_args(), 2);
    if matches!(mode, Mode::Help) {
        print!("{}", cli_help());
        return;
    }
    let shot_cfg = matches!(mode, Mode::Screenshot { .. }).then(|| {
        let view = unwrap_or_exit(
            ShotView::parse(&std::env::var("SLIM_DESKTOP_SHOT_VIEW").unwrap_or_default()),
            2,
        );
        let theme = unwrap_or_exit(
            ShotTheme::parse(&std::env::var("SLIM_DESKTOP_SHOT_THEME").unwrap_or_default()),
            2,
        );
        (view, theme)
    });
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
                Mode::Help | Mode::SwarmMcp { .. } => {
                    unreachable!("modo sem janela já tratado antes do eframe")
                }
                Mode::Normal => {
                    let path = store::data_dir().join("state.json");
                    // O que foi lido antes só vale se o ambiente do shell não mudou a pasta de dados.
                    let (mut st, outcome) = match preload {
                        Some((early, loaded)) if early == path => loaded,
                        _ => store::load(&path),
                    };
                    let (state_path, notice, bootstrapped) =
                        prepare_normal_launch(path, &mut st, outcome);
                    let mut app = App::new(st, state_path, notice);
                    if bootstrapped {
                        app.mark_dirty();
                    }
                    Box::new(Shell::new(app, None))
                }
                Mode::Screenshot { out } => {
                    let (view, shot_theme) = shot_cfg.unwrap_or((None, None));
                    let mut st = demo_store();
                    match shot_theme {
                        Some(ShotTheme::Light) => st.settings.theme = store::ThemePref::Light,
                        Some(ShotTheme::Dark) => st.settings.theme = store::ThemePref::Dark,
                        None => {}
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
                    match view {
                        Some(ShotView::New) => st.selected_session = None,
                        Some(ShotView::Empty) => {
                            st.projects.clear();
                            st.sessions.clear();
                            st.selected_session = None;
                        }
                        Some(ShotView::Panel) => st.settings.show_workspace = true,
                        // A sidebar recolhida: só o trilho com os pontos dos projetos.
                        Some(ShotView::Rail) => st.settings.sidebar_collapsed = true,
                        // A conversa com seis turnos: os três mais antigos aparecem recolhidos.
                        Some(ShotView::Turns) => {
                            if let Some(s) = st.selected_session.and_then(|id| st.session_mut(id)) {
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
                        Some(ShotView::Code) => code_mode_demo(&mut st),
                        // A sessão aberta termina num erro do provedor (o cartão de erro).
                        Some(ShotView::Error) => {
                            if let Some(s) = st.selected_session.and_then(|id| st.session_mut(id)) {
                                let text = "provider error: tools.2.custom.input_schema: input_schema does not support oneOf, allOf, or anyOf at the top level\nTask remains pending verification; this run did not confirm completion.".to_string();
                                s.messages.push(store::Msg::Status {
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
                    match view {
                        Some(ShotView::Settings("general")) => app.open_settings(),
                        Some(ShotView::Settings(tab)) => app.demo_settings(tab),
                        Some(ShotView::Providers(v)) => app.demo_providers(v),
                        Some(ShotView::Dialog) => app.open_new_project(),
                        Some(ShotView::Demo(v)) => app.demo_view(v),
                        Some(ShotView::Subagents(v)) => app.demo_subagents(v),
                        // swarm-board|agents|graph|replay|summary|data|footer|closed: o painel do swarm com um swarm de exemplo.
                        Some(ShotView::Swarm(tab)) => {
                            let root = std::env::temp_dir()
                                .join(format!("slim-desktop-shot-swarm-{}", std::process::id()));
                            if app.demo_swarm(root, tab).is_none() {
                                eprintln!("não consegui montar o swarm de exemplo");
                            }
                        }
                        Some(ShotView::Toast) => {
                            app.toast("Mensagem na fila: vai para o agente quando ele terminar.");
                            app.toast_with("Conectado: OpenAI Codex", app::ToastIcon::Ok, None);
                        }
                        _ => {}
                    }
                    #[cfg(unix)]
                    if matches!(
                        view,
                        Some(ShotView::Stall | ShotView::Subagents("subagents-waiting"))
                    ) {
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
        self.app.cancel_all_assist();
        self.app.stop_all_swarms_for_exit();
        self.app.sync_all_subagent_tokens();
        agent::stop_all_blocking(
            self.app
                .runs
                .values()
                .chain(self.app.closing.values().map(|(h, _)| h)),
        );
        // Aguarda brevemente threads de `git worktree` em voo antes de encerrar o processo.
        let wt_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while crate::swarm::inprocess::has_inflight_worktrees()
            && std::time::Instant::now() < wt_deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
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
                            *util::lock_unpoisoned(&err) = Some(e);
                        }
                        done.store(true, Ordering::SeqCst);
                        c2.request_repaint();
                    });
                }
                if self.shot_done.load(Ordering::SeqCst) {
                    if let Some(e) = util::lock_unpoisoned(&self.shot_err).take() {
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
    let bytes: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(|c| c.to_srgba_unmultiplied())
        .collect();
    image::save_buffer_with_format(
        out,
        &bytes,
        w as u32,
        h as u32,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())
}

const DEMO_MODEL: &str = "GPT-5.6 Sol";

fn demo_tool(
    id: &str,
    name: &str,
    input: &str,
    output: &str,
    is_error: bool,
    span_s: (u64, u64),
    now: u64,
) -> Msg {
    Msg::Tool {
        id: id.into(),
        name: name.into(),
        input: input.into(),
        output: Some(output.into()),
        is_error,
        started_ms: now - span_s.0 * 1000,
        ended_ms: now - span_s.1 * 1000,
    }
}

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
        demo_tool("1", "Read", "{\"file_path\":\"src/theme.rs\"}", "…", false, (48, 44), now),
        demo_tool("t", "TodoWrite", "{\"todos\":[{\"content\":\"Ler como o tema é aplicado\",\"status\":\"completed\"},{\"content\":\"Pôr o seletor nas Configurações\",\"status\":\"in_progress\"},{\"content\":\"Rodar os testes\",\"status\":\"pending\"}]}", "ok", false, (43, 42), now),
        demo_tool("2", "Edit", "{\"file_path\":\"src/app.rs\",\"old_string\":\"a\\nb\\nc\",\"new_string\":\"a\\nb\\nc\\nd\\ne\\nf\\ng\\nh\\ni\\nj\\nk\\nl\\nm\\nn\\no\"}", "ok", false, (40, 30), now),
        demo_tool("3", "Bash", "{\"command\":\"cargo test\"}", "test result: ok. 24 passed", false, (20, 6), now),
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
    let Some(s) = st.session_mut(sid) else { return };
    s.title = "Trocar o tema sem reiniciar".into();
    s.messages = vec![
        Msg::User { text: "Faça a troca de tema valer na hora, sem reiniciar o app.".into(), at_ms: now - 60_000, model: DEMO_MODEL.into() },
        demo_tool("c1", "codemode", "const [theme, app] = await Promise.all([…", "{\"theme\":\"src/theme.rs\",\"calls\":2}", false, (58, 52), now),
        demo_tool("c1:1", "read", "{\"path\":\"src/theme.rs\"}", "pub fn apply(ctx: &egui::Context) {", false, (57, 56), now),
        demo_tool("c1:2", "search", "{\"query\":\"set_visuals\"}", "src/app.rs\n412: ctx.set_visuals(v);", false, (57, 55), now),
        demo_tool("c1:3", "mcp", "github.search_issues", "[]", false, (56, 54), now),
        demo_tool("c2", "codemode", "await slim.patch({ path: \"src/app.rs\", edits: […", "codemode failed after 1 tool call(s); stored values and prior tool effects remain, do not replay the cell automatically.\nError: Unexpected identifier 'pathsFound'\n    at eval_script:3:9", true, (50, 49), now),
        demo_tool("c3", "codemode", "const r = await slim.patch({ path: \"src/app.rs\"…", "null\nconsole:\npatched src/app.rs; 2 edits applied", false, (46, 38), now),
        demo_tool("c3:1", "patch", "{\"path\":\"src/app.rs\",\"added\":6,\"removed\":2,\"patch\":\"@@ -410,2 +410,6 @@\\n-    ctx.set_visuals(v);\\n-    self.restart = true;\\n+    ctx.set_visuals(v);\\n+    ctx.request_repaint();\\n+    self.theme_changed_at = now;\\n+    // sem reiniciar\\n+    self.dirty = true;\\n+    return;\\n\"}", "ok", false, (45, 44), now),
        demo_tool("c3:2", "shell", "{\"command\":\"cargo test theme\"}", "test result: ok. 6 passed", false, (44, 39), now),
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
    let img = image::load_from_memory_with_format(
        include_bytes!("../assets/icon.png"),
        image::ImageFormat::Png,
    )
    .ok()?;
    if !img.color().has_alpha() {
        return None;
    }
    let rgba = img.into_rgba8();
    Some(egui::IconData {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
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

    #[test]
    fn shot_view_and_theme_parsers_enforce_typed_contracts() {
        assert_eq!(ShotView::parse("").unwrap(), None);
        for name in ShotView::ALL_NAMES {
            assert!(
                ShotView::parse(name).unwrap().is_some(),
                "view listada em ALL_NAMES deve fazer parse: {name}"
            );
        }
        assert!(ShotView::parse("nao-existe").is_err());
        assert_eq!(ShotTheme::parse("").unwrap(), None);
        assert_eq!(ShotTheme::parse("light").unwrap(), Some(ShotTheme::Light));
        assert_eq!(ShotTheme::parse("dark").unwrap(), Some(ShotTheme::Dark));
        assert!(ShotTheme::parse("sepia").is_err());
    }

    #[test]
    fn cli_help_flag_and_usage_text_document_modes() {
        assert_eq!(parse_args_from(&["--help".into()]).unwrap(), Mode::Help);
        assert_eq!(parse_args_from(&["-h".into()]).unwrap(), Mode::Help);
        let help = cli_help();
        for token in [
            "--screenshot",
            "--self-test",
            "--swarm-mcp",
            "--swarm-live",
            "SLIM_DESKTOP_SHOT_VIEW",
            "SLIM_DESKTOP_SHOT_THEME",
        ] {
            assert!(help.contains(token), "faltou {token} em cli_help()");
        }
    }

    #[test]
    fn prop_b71_bundle_verify_checks_id_codesign_uuid_and_mtime() {
        use std::process::Command;
        use std::time::{Duration, SystemTime};

        let script_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/bundle-macos.sh");
        let script_src = std::fs::read_to_string(&script_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", script_path.display()));

        // Contrato estático no script real: verifica codesign, dwarfdump --uuid, CFBundleIdentifier e mtime >=, sem cmp -s.
        assert!(script_src.contains("CFBundleIdentifier"));
        assert!(script_src.contains("codesign --verify --deep --strict"));
        assert!(script_src.contains("dwarfdump --uuid"));
        assert!(script_src.contains(r#"if [ "$m_inst" -lt "$m_built" ]"#));
        assert!(!script_src.contains(r#"cmp -s "$built_bin" "$installed_bin""#));

        // Prepara dois binários Mach-O mínimos reais com LC_UUIDs distintos em diretório isolado.
        let fixtures = crate::util::TestDir::new("prop-b71-fixtures");
        let compile_macho = |name: &str, ret: i32| -> std::path::PathBuf {
            let src = fixtures.join(format!("{name}.c"));
            let out_bin = fixtures.join(name);
            std::fs::write(&src, format!("int main(void) {{ return {ret}; }}\n")).unwrap();
            let st = Command::new("cc")
                .args([src.to_str().unwrap(), "-o", out_bin.to_str().unwrap()])
                .status()
                .expect("cc available on macOS");
            assert!(st.success(), "cc failed compiling {name}");
            out_bin
        };
        let bin_a = compile_macho("bin_a", 0);
        let bin_b = compile_macho("bin_b", 42);

        let uuid_of = |p: &std::path::Path| -> String {
            let out = Command::new("dwarfdump")
                .args(["--uuid", p.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .find_map(|l| {
                    l.strip_prefix("UUID: ")
                        .and_then(|r| r.split_whitespace().next())
                })
                .unwrap_or("")
                .to_string()
        };
        let uuid_a = uuid_of(&bin_a);
        let uuid_b = uuid_of(&bin_b);
        assert!(!uuid_a.is_empty() && !uuid_b.is_empty() && uuid_a != uuid_b);

        #[derive(Clone, Copy, Debug)]
        enum BundleScenario {
            ValidWithAdHocSign,
            WrongBundleId,
            WrongVersion,
            BrokenCodesign,
            UuidMismatch,
            StaleMtime,
        }

        let scenarios = [
            BundleScenario::ValidWithAdHocSign,
            BundleScenario::WrongBundleId,
            BundleScenario::WrongVersion,
            BundleScenario::BrokenCodesign,
            BundleScenario::UuidMismatch,
            BundleScenario::StaleMtime,
        ];

        let seq = std::cell::Cell::new(0usize);
        crate::prop_harness::check_no_shrink(
            "prop_b71_bundle_verify",
            6,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                // Garante cobertura de todos os cenários e depois aleatoriza livremente.
                let scenario = if idx < scenarios.len() {
                    scenarios[idx]
                } else {
                    *r.pick(&scenarios)
                };
                let ver = format!("{}.{}.{}", r.range(0, 9), r.range(0, 20), r.range(0, 99));
                let build_ver = format!("{ver}.20261205{:06}", r.range(0, 999_999));
                let mtime_delta = r.range(0, 300) as u64;
                let stale_delta = r.range(1, 300) as u64;
                let bad_id = format!("com.invalid.app{}", r.range(1, 999));
                let bad_ver = format!("{}.{}.{}", r.range(10, 19), r.range(0, 9), r.range(0, 9));
                let tamper_plist = r.bool();
                (
                    scenario,
                    ver,
                    build_ver,
                    mtime_delta,
                    stale_delta,
                    bad_id,
                    bad_ver,
                    tamper_plist,
                )
            },
            |(
                scenario,
                ver,
                build_ver,
                mtime_delta,
                stale_delta,
                bad_id,
                bad_ver,
                tamper_plist,
            )| {
                let sandbox = crate::util::TestDir::new("prop-b71-sandbox");
                let apps_dir = sandbox.join("apps");
                let scripts_dir = sandbox.join("scripts");
                let release_dir = sandbox.join("target/release");
                let target_app = apps_dir.join("Slim Desktop.app");
                let macos_dir = target_app.join("Contents/MacOS");
                std::fs::create_dir_all(&scripts_dir).map_err(|e| e.to_string())?;
                std::fs::create_dir_all(&release_dir).map_err(|e| e.to_string())?;
                std::fs::create_dir_all(&macos_dir).map_err(|e| e.to_string())?;

                std::fs::write(
                    sandbox.join("Cargo.toml"),
                    format!("[package]\nname = \"slim-desktop\"\nversion = \"{ver}\"\n"),
                )
                .map_err(|e| e.to_string())?;

                let sandbox_script = script_src
                    .replace("local dest=\"/Applications\"", "local dest=\"$root/apps\"")
                    .replace("BIN=\"slim-desktop\"", "BIN=\"slim-desktop-prop\"");
                if !sandbox_script.contains("local dest=\"$root/apps\"")
                    || !sandbox_script.contains("BIN=\"slim-desktop-prop\"")
                {
                    return Err("failed to sandbox bundle-macos.sh".into());
                }
                let sandbox_script_path = scripts_dir.join("bundle-macos.sh");
                std::fs::write(&sandbox_script_path, &sandbox_script).map_err(|e| e.to_string())?;

                let built_bin = release_dir.join("slim-desktop-prop");
                let installed_bin = macos_dir.join("slim-desktop-prop");
                std::fs::copy(&bin_a, &built_bin).map_err(|e| e.to_string())?;
                let src_inst = if matches!(scenario, BundleScenario::UuidMismatch) {
                    &bin_b
                } else {
                    &bin_a
                };
                std::fs::copy(src_inst, &installed_bin).map_err(|e| e.to_string())?;

                let plist_id = if matches!(scenario, BundleScenario::WrongBundleId) {
                    bad_id.as_str()
                } else {
                    "dev.slim.desktop"
                };
                let plist_ver = if matches!(scenario, BundleScenario::WrongVersion) {
                    bad_ver.as_str()
                } else {
                    ver.as_str()
                };
                let plist_path = target_app.join("Contents/Info.plist");
                let plist_xml = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Slim Desktop</string>
  <key>CFBundleIdentifier</key><string>{plist_id}</string>
  <key>CFBundleExecutable</key><string>slim-desktop-prop</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{plist_ver}</string>
  <key>CFBundleVersion</key><string>{build_ver}</string>
</dict>
</plist>
"#
                );
                std::fs::write(&plist_path, &plist_xml).map_err(|e| e.to_string())?;

                let sign_status = Command::new("codesign")
                    .args(["--force", "--sign", "-", target_app.to_str().unwrap()])
                    .output()
                    .map_err(|e| format!("codesign spawn failed: {e}"))?;
                if !sign_status.status.success() {
                    return Err(format!(
                        "codesign failed: {}",
                        String::from_utf8_lossy(&sign_status.stderr)
                    ));
                }

                if matches!(scenario, BundleScenario::BrokenCodesign) {
                    if *tamper_plist {
                        let tampered = plist_xml.replace(
                            "<string>Slim Desktop</string>",
                            "<string>Slim Tampered</string>",
                        );
                        std::fs::write(&plist_path, tampered).map_err(|e| e.to_string())?;
                    } else {
                        let _ = std::fs::remove_dir_all(target_app.join("Contents/_CodeSignature"));
                    }
                }

                // Ajusta mtimes inteiros determinísticos depois do codesign para evitar arredondamento sub-segundo.
                let base_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
                let (built_time, inst_time) = match scenario {
                    BundleScenario::StaleMtime => {
                        (base_time + Duration::from_secs(*stale_delta), base_time)
                    }
                    _ => (base_time, base_time + Duration::from_secs(*mtime_delta)),
                };
                std::fs::File::options()
                    .write(true)
                    .open(&built_bin)
                    .and_then(|f| f.set_modified(built_time))
                    .map_err(|e| e.to_string())?;
                std::fs::File::options()
                    .write(true)
                    .open(&installed_bin)
                    .and_then(|f| f.set_modified(inst_time))
                    .map_err(|e| e.to_string())?;

                let out = Command::new("bash")
                    .args([sandbox_script_path.to_str().unwrap(), "--verify"])
                    .output()
                    .map_err(|e| format!("bash --verify spawn failed: {e}"))?;
                let stderr = String::from_utf8_lossy(&out.stderr);

                match scenario {
                    BundleScenario::ValidWithAdHocSign => {
                        if !out.status.success() {
                            return Err(format!("valid ad-hoc bundle failed --verify: {stderr}"));
                        }
                        // Confirma que a assinatura ad-hoc realmente alterou bytes brutos (onde cmp -s falharia).
                        let raw_built = std::fs::read(&built_bin).map_err(|e| e.to_string())?;
                        let raw_inst = std::fs::read(&installed_bin).map_err(|e| e.to_string())?;
                        if raw_built == raw_inst {
                            return Err(
                                "expected ad-hoc codesign to alter installed binary bytes".into()
                            );
                        }
                    }
                    BundleScenario::WrongBundleId => {
                        if out.status.success() || !stderr.contains("CFBundleIdentifier") {
                            return Err(format!(
                                "WrongBundleId should fail with CFBundleIdentifier diagnostic, got status={}, stderr={stderr}",
                                out.status
                            ));
                        }
                    }
                    BundleScenario::WrongVersion => {
                        if out.status.success() || !stderr.contains("CFBundleShortVersionString") {
                            return Err(format!(
                                "WrongVersion should fail with CFBundleShortVersionString diagnostic, got status={}, stderr={stderr}",
                                out.status
                            ));
                        }
                    }
                    BundleScenario::BrokenCodesign => {
                        if out.status.success() || !stderr.contains("assinatura") {
                            return Err(format!(
                                "BrokenCodesign should fail with signature diagnostic, got status={}, stderr={stderr}",
                                out.status
                            ));
                        }
                    }
                    BundleScenario::UuidMismatch => {
                        if out.status.success() || !stderr.contains("UUID Mach-O") {
                            return Err(format!(
                                "UuidMismatch should fail with UUID Mach-O diagnostic, got status={}, stderr={stderr}",
                                out.status
                            ));
                        }
                    }
                    BundleScenario::StaleMtime => {
                        if out.status.success() || !stderr.contains("desatualizado") {
                            return Err(format!(
                                "StaleMtime should fail with stale diagnostic, got status={}, stderr={stderr}",
                                out.status
                            ));
                        }
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn read_error_disables_autosave_and_skips_bootstrap_dirty_marking() {
        let mut st = store::Store::default();
        let path = PathBuf::from("/tmp/slim-test/state.json");
        let (state_path, notice, bootstrapped) = prepare_normal_launch(
            path,
            &mut st,
            store::LoadOutcome::ReadError("permission denied".into()),
        );
        assert!(state_path.is_none());
        assert!(!bootstrapped);
        let msg = notice.expect("esperava aviso de erro de leitura");
        assert!(msg.contains("state.json"));
        assert!(msg.contains("desativado"));
        assert!(!st.settings.chrome_devtools_mcp_bootstrapped);
        assert!(!st.settings.agent_browser_skill_bootstrapped);
    }
}
