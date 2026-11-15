//! Tipos de uma execução do agente e o que a tela usa deles. O harness é um só: o Slim, que roda
//! dentro do processo do Slim Desktop (ver slim.rs).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::Receiver;

/// Quem acorda a tela quando um agente manda algo (sem ela ter de olhar de tempos em tempos).
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Define, uma vez, como acordar a tela (o app passa o `request_repaint` da janela).
pub fn set_waker(f: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(f));
}

/// Avisa a tela de que há eventos novos esperando.
pub(crate) fn wake() {
    if let Some(f) = WAKER.get() {
        f();
    }
}

/// Tamanho máximo guardado de uma saída de ferramenta (evita sessões gigantes no disco).
pub const MAX_TOOL_OUTPUT: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AgentKind {
    /// O harness do app: roda dentro do processo do Slim Desktop, sem CLI (ver slim.rs).
    #[default]
    Slim,
    /// Agente de teste interno (sem custo nem rede), usado pelo --self-test e pelos testes.
    Mock,
    /// Programa de fora de versões antigas (Claude Code, Codex, OpenCode). Só existe para ler
    /// arquivos antigos: os projetos passam para o Slim ao abrir (`Store::migrate_to_slim`).
    #[serde(alias = "Claude", alias = "Codex", alias = "OpenCode")]
    Legacy,
}

impl AgentKind {
    /// O harness de verdade (provedores, modelos e esforço vêm do Slim).
    pub fn is_native(self) -> bool {
        self == AgentKind::Slim
    }

    /// Níveis que o agente distingue de verdade: o Slim só tem só leitura ou automático.
    pub fn autonomy_choices(self) -> &'static [Autonomy] {
        match self {
            AgentKind::Mock => &Autonomy::ALL,
            AgentKind::Slim | AgentKind::Legacy => &[Autonomy::ReadOnly, Autonomy::Full],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Slim => "Slim",
            AgentKind::Mock => "Teste",
            AgentKind::Legacy => "programa antigo",
        }
    }

    /// Níveis de esforço de raciocínio que o agente aceita, do menor ao maior (ids do `--effort`
    /// do Slim). Vazio: o agente não tem essa opção.
    pub fn effort_levels(self) -> &'static [&'static str] {
        match self {
            AgentKind::Slim => &["low", "medium", "high", "xhigh", "max", "ultra"],
            AgentKind::Mock | AgentKind::Legacy => &[],
        }
    }

    /// O esforço que vale de fato: o pedido, se o agente aceita; senão o padrão (vazio).
    pub fn effort_for(self, effort: &str) -> &'static str {
        let e = effort.trim();
        self.effort_levels().iter().find(|l| **l == e).copied().unwrap_or("")
    }

    /// Nome do nível de esforço na interface.
    pub fn effort_label(id: &str) -> &'static str {
        match id {
            "low" => "Baixo",
            "medium" => "Médio",
            "high" => "Alto",
            "xhigh" => "Muito alto",
            "max" => "Máximo",
            "ultra" => "Ultra",
            _ => "Padrão",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Autonomy {
    /// Só lê e planeja.
    ReadOnly,
    /// Edita arquivos do projeto.
    #[default]
    Edit,
    /// Sem travas: comandos e edições sem pedir.
    Full,
}

impl Autonomy {
    pub const ALL: [Autonomy; 3] = [Autonomy::ReadOnly, Autonomy::Edit, Autonomy::Full];

    /// Nome curto, para o seletor de modo do composer.
    pub fn short(self) -> &'static str {
        match self {
            Autonomy::ReadOnly => "Só leitura",
            Autonomy::Edit => "Editar",
            Autonomy::Full => "Acesso total",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Autonomy::ReadOnly => "Responde e planeja. Não altera arquivos.",
            Autonomy::Edit => "Edita os arquivos do projeto.",
            Autonomy::Full => "Edita e roda comandos sem pedir.",
        }
    }

    /// O nível que vale de fato neste agente: os que não têm "Editar" tratam-no como acesso total.
    pub fn shown_for(self, kind: AgentKind) -> Autonomy {
        if kind.autonomy_choices().contains(&self) { self } else { Autonomy::Full }
    }
}

/// O que uma execução do agente produz, em ordem.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    SessionId(String),
    Text(String),
    /// Pedaço de resposta ao vivo (agente nativo): continua a última mensagem do agente.
    TextDelta(String),
    ThinkingDelta(String),
    /// Sinal de vida sem conteúdo (progresso de ferramenta, espera do provedor).
    Beat,
    ToolStart { id: String, name: String, input: String },
    ToolEnd { id: String, output: String, is_error: bool },
    Done { summary: String, is_error: bool },
    Error(String),
    /// Linha que não é JSON (o agente imprimiu texto puro).
    Raw(String),
    /// O processo terminou; código de saída e o fim do stderr.
    Exited { code: Option<i32>, stderr_tail: String },
    /// O agente parou para esperar a pessoa: uma permissão, uma pergunta ou uma informação.
    /// A resposta volta por `RunHandle::reply` com o mesmo `id`.
    Ask { id: String, kind: AskKind, text: String, options: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    /// Pode fazer isto? (Permitir ou Recusar.)
    Approval,
    /// Uma pergunta com opções e resposta livre.
    Question,
    /// Um texto que só a pessoa sabe (as opções são sugestões).
    Input,
}

/// Resposta da pessoa a um `AgentEvent::Ask`.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Approve,
    Reject,
    /// Uma das opções oferecidas (índice e texto).
    Choice(usize, String),
    /// Resposta escrita.
    Text(String),
}

pub struct RunRequest {
    pub kind: AgentKind,
    pub cwd: PathBuf,
    pub prompt: String,
    pub resume: Option<String>,
    pub model: String,
    /// Esforço de raciocínio ("" = padrão do agente); só vai adiante se o agente aceitar o nível.
    pub effort: String,
    pub autonomy: Autonomy,
    /// Sessão que é agente de um swarm: as ferramentas do quadro e as instruções do papel.
    pub swarm: Option<SwarmRun>,
}

/// O que um agente de swarm recebe a mais em cada execução (ver `swarm/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmRun {
    /// Nome do servidor do quadro (as ferramentas viram `mcp__<nome>__…`).
    pub server: String,
    /// O servidor do quadro: programa e argumentos (o próprio app em modo `--swarm-mcp`).
    pub command: String,
    pub args: Vec<String>,
    /// Instruções do papel: abrem a primeira mensagem da conversa.
    pub system_prompt: String,
}

pub struct RunHandle {
    pub rx: Receiver<AgentEvent>,
    control: crate::slim::Control,
}

impl RunHandle {
    pub(crate) fn new(rx: Receiver<AgentEvent>, control: crate::slim::Control) -> Self {
        RunHandle { rx, control }
    }

    /// Responde a um pedido do agente; false se ele já não aceita respostas (saiu).
    pub fn reply(&self, id: &str, reply: Reply) -> bool {
        self.control.reply(id, reply)
    }

    /// Para o agente: o Slim fecha o turno, encerra os comandos que abriu e guarda a sessão. Não
    /// trava a interface (o fim chega como `Exited`).
    pub fn stop(&self) {
        self.control.cancel();
    }
}

/// Só para fotos de conferência e testes: um "agente" calado que fica trabalhando até `seconds`
/// passarem ou alguém o parar.
pub fn spawn_silent(seconds: u32) -> std::io::Result<RunHandle> {
    crate::slim::spawn_silent(seconds)
}

/// Ao fechar o app: pede o fim de todos de uma vez e espera (no máximo `STOP_GRACE`, olhando
/// a cada `STOP_POLL`). Bloqueia, porque depois o processo acaba.
pub fn stop_all_blocking<'a>(handles: impl IntoIterator<Item = &'a RunHandle>) {
    let handles: Vec<&RunHandle> = handles.into_iter().collect();
    for h in &handles {
        h.control.shutdown();
    }
    let deadline = std::time::Instant::now() + STOP_GRACE;
    while handles.iter().any(|h| !h.control.is_done()) && std::time::Instant::now() < deadline {
        std::thread::sleep(STOP_POLL);
    }
}

/// Tempo de espera pelo fim do agente, e o intervalo das conferências.
pub const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
pub const STOP_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Pastas onde os instaladores costumam colocar programas. Apps abertos pelo Finder herdam um
/// PATH mínimo, então elas são somadas ao PATH dos comandos que o app roda.
pub fn extra_path_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for d in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin", ".opencode/bin", ".volta/bin"] {
            v.push(home.join(d));
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        v.push(PathBuf::from(d));
    }
    v
}

pub fn child_path_env() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in extra_path_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

pub fn spawn(req: RunRequest) -> std::io::Result<RunHandle> {
    if !req.cwd.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("a pasta do projeto não existe: {}", req.cwd.display()),
        ));
    }
    Ok(crate::slim::spawn(req))
}

pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… ({} caracteres omitidos)", &s[..end], s.len() - end)
}

/// Resumo de uma entrada de ferramenta em uma linha (o comando, o caminho…).
pub fn tool_input_summary(input: &Value) -> String {
    for key in ["command", "file_path", "path", "pattern", "url", "query", "description", "prompt"] {
        if let Some(v) = input.get(key).and_then(|x| x.as_str()) {
            return v.lines().next().unwrap_or("").to_string();
        }
    }
    match input {
        Value::String(s) => s.lines().next().unwrap_or("").to_string(),
        Value::Null => String::new(),
        other => {
            let t = other.to_string();
            clip(&t, 160)
        }
    }
}


/// Ferramentas com que os agentes mantêm uma lista de tarefas: TodoWrite (Claude Code e
/// OpenCode), update_plan (Codex), write_todos (Gemini CLI) e todo_write.
pub fn is_todo_tool(name: &str) -> bool {
    ["todowrite", "update_plan", "write_todos", "todo_write"].iter().any(|t| name.eq_ignore_ascii_case(t))
}

/// Pasta exibida de forma curta (~/...).
pub fn short_path(p: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = p.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    p.display().to_string()
}

/// Número com vírgula decimal, como se escreve em português ("48,2").
pub fn decimal_br(x: f64, places: usize) -> String {
    format!("{x:.places$}").replacen('.', ",", 1)
}

/// Inteiro com ponto nos milhares ("19.052").
pub fn int_br(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Tempo em segundos inteiros: "42 s", "2 min 5 s", "1 h 3 min".
pub fn fmt_secs(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s.is_multiple_of(60) => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ if s % 3600 / 60 == 0 => format!("{} h", s / 3600),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// Tempo em milissegundos: com uma casa abaixo de 10 s ("4,2 s"), depois como `fmt_secs`.
pub fn fmt_ms(ms: u64) -> String {
    if ms < 9_950 { format!("{} s", decimal_br(ms as f64 / 1000.0, 1)) } else { fmt_secs((ms + 500) / 1000) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_and_durations_read_like_portuguese() {
        assert_eq!(decimal_br(48.24, 1), "48,2");
        assert_eq!(decimal_br(0.0123, 4), "0,0123");
        assert_eq!(int_br(0), "0");
        assert_eq!(int_br(999), "999");
        assert_eq!(int_br(1000), "1.000");
        assert_eq!(int_br(19052), "19.052");
        assert_eq!(int_br(1234567), "1.234.567");
        assert_eq!(fmt_secs(0), "0 s");
        assert_eq!(fmt_secs(42), "42 s");
        assert_eq!(fmt_secs(60), "1 min");
        assert_eq!(fmt_secs(125), "2 min 5 s");
        assert_eq!(fmt_secs(3600), "1 h");
        assert_eq!(fmt_secs(3725), "1 h 2 min");
        assert_eq!(fmt_ms(0), "0,0 s");
        assert_eq!(fmt_ms(4230), "4,2 s");
        assert_eq!(fmt_ms(9949), "9,9 s");
        assert_eq!(fmt_ms(9960), "10 s");
        assert_eq!(fmt_ms(48_200), "48 s");
        assert_eq!(fmt_ms(125_400), "2 min 5 s");
    }

    #[test]
    fn mode_choices_match_what_each_agent_distinguishes() {
        for kind in [AgentKind::Slim, AgentKind::Legacy, AgentKind::Mock] {
            let choices = kind.autonomy_choices();
            assert!(choices.contains(&Autonomy::ReadOnly) && choices.contains(&Autonomy::Full), "{kind:?}");
            for a in Autonomy::ALL {
                assert!(choices.contains(&a.shown_for(kind)), "{kind:?} {a:?}");
            }
            assert_eq!(Autonomy::ReadOnly.shown_for(kind), Autonomy::ReadOnly);
        }
        assert_eq!(Autonomy::Edit.shown_for(AgentKind::Slim), Autonomy::Full);
        assert_eq!(Autonomy::Edit.shown_for(AgentKind::Legacy), Autonomy::Full);
    }

    #[test]
    fn only_the_slim_takes_an_effort_level() {
        assert_eq!(AgentKind::Slim.effort_for(" ultra "), "ultra");
        assert_eq!(AgentKind::Slim.effort_for("high; rm -rf /"), "");
        assert_eq!(AgentKind::Slim.effort_for(""), "");
        assert_eq!(AgentKind::Mock.effort_for("low"), "");
        assert_eq!(AgentKind::Legacy.effort_for("high"), "");
    }

    #[test]
    fn old_files_with_outside_programs_still_load() {
        for old in ["Claude", "Codex", "OpenCode"] {
            assert_eq!(serde_json::from_str::<AgentKind>(&format!("\"{old}\"")).unwrap(), AgentKind::Legacy, "{old}");
        }
        for kind in [AgentKind::Slim, AgentKind::Mock, AgentKind::Legacy] {
            assert_eq!(serde_json::from_str::<AgentKind>(&serde_json::to_string(&kind).unwrap()).unwrap(), kind);
        }
    }

    #[test]
    fn clip_respects_char_boundaries() {
        let s = "ááááá";
        assert!(clip(s, 3).starts_with('á'));
        assert_eq!(clip("abc", 10), "abc");
    }

    fn req(cwd: PathBuf, prompt: &str) -> RunRequest {
        RunRequest { kind: AgentKind::Mock, cwd, prompt: prompt.into(), resume: None, model: String::new(), effort: String::new(), autonomy: Autonomy::Edit, swarm: None }
    }

    #[test]
    fn mock_agent_runs_end_to_end() {
        let handle = spawn(req(std::env::temp_dir(), "teste\nsegunda linha")).unwrap();
        let events: Vec<_> = handle.rx.iter().collect();
        assert!(events.contains(&AgentEvent::SessionId("mock-session-1".into())));
        assert!(events.contains(&AgentEvent::Text("Recebi: teste".into())));
        assert!(events.contains(&AgentEvent::ToolEnd { id: "t1".into(), output: "Cargo.toml\nsrc".into(), is_error: false }));
        assert!(matches!(events.last(), Some(AgentEvent::Exited { code: Some(0), .. })));
    }

    #[test]
    fn stop_all_blocking_ends_every_agent() {
        let a = spawn_silent(60).unwrap();
        let b = spawn_silent(60).unwrap();
        let t = std::time::Instant::now();
        stop_all_blocking([&a, &b]);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "o agente calado atende na hora");
        assert!(a.control.is_done() && b.control.is_done());
    }

    #[test]
    fn spawn_refuses_missing_folder() {
        assert!(spawn(req(PathBuf::from("/caminho/que/nao/existe"), "")).is_err());
    }
}
