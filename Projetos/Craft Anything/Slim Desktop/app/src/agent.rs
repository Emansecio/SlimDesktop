//! Tipos de uma execução do agente e o que a tela usa deles. O harness é um só: o Slim, que roda
//! dentro do processo do Slim Desktop (ver slim.rs).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

/// Quem acorda a tela quando um agente manda algo (sem ela ter de olhar de tempos em tempos).
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// Coalesce múltiplos `wake()` entre dois ciclos de `App::background()` em um único `request_repaint`.
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Define, uma vez, como acordar a tela (o app passa o `request_repaint` da janela).
pub fn set_waker(f: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(f));
}

/// Avisa a tela de que há eventos novos esperando.
pub(crate) fn wake() {
    if let Some(f) = WAKER.get()
        && !WAKE_PENDING.swap(true, Ordering::SeqCst)
    {
        f();
    }
}

/// Limpa o sinal pendente antes de drenar os canais no início de `App::background()`.
pub(crate) fn clear_wake() {
    WAKE_PENDING.store(false, Ordering::SeqCst);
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

    /// Níveis que o agente distingue de verdade: o Slim tem só leitura, plano, código e
    /// automático (os mesmos do `/mode` do terminal, na ordem do ⇧Tab de lá).
    pub fn autonomy_choices(self) -> &'static [Autonomy] {
        match self {
            AgentKind::Mock => &Autonomy::MOCK_ALL,
            AgentKind::Slim => &[
                Autonomy::ReadOnly,
                Autonomy::Plan,
                Autonomy::Code,
                Autonomy::Full,
            ],
            AgentKind::Legacy => &[Autonomy::ReadOnly, Autonomy::Full],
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
            AgentKind::Slim => &["off", "low", "medium", "high", "xhigh", "max", "ultra"],
            AgentKind::Mock | AgentKind::Legacy => &[],
        }
    }

    /// O esforço que vale de fato: o pedido, se o agente aceita; senão o padrão (vazio).
    pub fn effort_for(self, effort: &str) -> &'static str {
        let e = effort.trim();
        self.effort_levels()
            .iter()
            .find(|l| **l == e)
            .copied()
            .unwrap_or("")
    }

    /// Nome do nível de esforço na interface.
    pub fn effort_label(id: &str) -> &'static str {
        match id {
            "off" => "Sem raciocínio",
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
    /// Só investiga e relata um plano (o modo Plan do Slim): nada de editar nem de rodar comandos.
    Plan,
    /// Acesso total exercido por programas (o modo Code do Slim): a cada passo o modelo escreve
    /// um programa JavaScript que lê, edita, roda comandos e chama MCP, com chamadas em paralelo.
    Code,
}

impl Autonomy {
    pub const MOCK_ALL: [Autonomy; 3] = [Autonomy::ReadOnly, Autonomy::Edit, Autonomy::Full];

    /// Nome curto, para o seletor de modo do composer.
    pub fn short(self) -> &'static str {
        match self {
            Autonomy::ReadOnly => "Só leitura",
            Autonomy::Edit => "Editar",
            Autonomy::Full => "Acesso total",
            Autonomy::Plan => "Planejar",
            Autonomy::Code => "Modo Código",
        }
    }

    /// Uma frase curta: tem de caber numa linha do menu de modo (`mode_hints_fit_the_menu` confere).
    pub fn hint(self) -> &'static str {
        match self {
            Autonomy::ReadOnly => "Responde e planeja. Não altera arquivos.",
            Autonomy::Edit => "Edita os arquivos do projeto.",
            Autonomy::Full => "Edita e roda comandos sem pedir.",
            Autonomy::Plan => "Investiga e planeja. Não edita nem executa.",
            Autonomy::Code => "Acesso total por programas JavaScript.",
        }
    }

    /// O nível que vale de fato neste agente: os que não têm "Editar" nem "Code Mode" tratam-nos como
    /// acesso total; os que não têm "Planejar", como só leitura.
    pub fn shown_for(self, kind: AgentKind) -> Autonomy {
        match self {
            _ if kind.autonomy_choices().contains(&self) => self,
            Autonomy::Plan => Autonomy::ReadOnly,
            _ => Autonomy::Full,
        }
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
    /// Raciocínio de um ciclo novo do agente (o anterior fechou o dele): sempre um bloco novo.
    Thinking(String),
    /// Sinal de vida sem conteúdo (progresso de ferramenta, espera do provedor).
    Beat,
    ToolStart {
        id: String,
        name: String,
        input: String,
    },
    ToolEnd {
        id: String,
        output: String,
        is_error: bool,
    },
    Done {
        summary: String,
        is_error: bool,
    },
    Error(String),
    /// Linha que não é JSON (o agente imprimiu texto puro).
    Raw(String),
    /// O processo terminou; código de saída e o fim do stderr.
    Exited {
        code: Option<i32>,
        stderr_tail: String,
    },
    /// O agente parou para esperar a pessoa: uma permissão, uma pergunta ou uma informação.
    /// A resposta volta por `RunHandle::reply` com o mesmo `id`.
    Ask {
        id: String,
        kind: AskKind,
        text: String,
        options: Vec<String>,
    },
    /// A entrada de um passo ficou mais completa (o diff de uma edição que deu certo).
    ToolInput {
        id: String,
        input: String,
    },
    /// Código-fonte do programa de um passo (`codemode`/`batch_code`): atualiza a entrada do passo
    /// sem sinalizar mutação no workspace.
    ToolSource {
        id: String,
        input: String,
    },
    /// O Slim recebeu a mensagem mandada com a execução em curso: entra na conversa agora.
    Steered(String),
    /// Mensagem em trânsito que o Slim não entregou: volta para a fila do app. `shown`: ela já
    /// tinha entrado na conversa (por um `Steered`) e sai de lá.
    Requeue {
        text: String,
        shown: bool,
    },
    /// A conexão com o provedor está pausada esperando "tentar de novo" (com o motivo); `None`:
    /// a execução voltou a andar.
    Paused(Option<String>),
    /// Contexto usado pela conversa e a janela do modelo, em tokens.
    Context {
        used: u64,
        window: u64,
    },
    /// O que o agente faz agora ("Conectando ao provedor"): passa, não fica na conversa.
    Activity(String),
    /// Espera explícita agendada para nova tentativa (em ms): adia o vigia de silêncio.
    RetryWait(u64),
    /// O Slim não retoma a sessão da conversa sem recuperá-la antes (o `--recover` do terminal).
    NeedsRecovery(crate::slim::Recovery),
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

#[derive(Clone)]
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
    /// Provedor em uso no Slim (`store_key`): trocar de provedor abre outro motor.
    pub provider: String,
    /// Mostra o resumo do raciocínio do modelo (o `--thinking-display` do Slim).
    pub show_thinking: bool,
    /// Anthropic Fast Mode (`"speed": "fast"`, opt-in, 2× custo por token).
    pub anthropic_fast: bool,
    /// Chave provisória por sessão local antes do primeiro `SessionId` (evita colisão em `(cwd, "")`).
    pub local_session_key: Option<String>,
}

/// O que um agente de swarm recebe a mais em cada execução (ver `swarm/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmRun {
    /// Nome do servidor do quadro (as ferramentas viram `mcp__<nome>__…`).
    pub server: String,
    /// O servidor do quadro: programa e argumentos (o próprio app em modo `--swarm-mcp`).
    pub command: String,
    pub args: Vec<String>,
    /// Instruções do papel: abrem a primeira mensagem do swarm.
    pub system_prompt: String,
    /// Injeta `system_prompt` nesta mensagem mesmo quando `RunRequest::resume` é `Some`.
    pub include_system_prompt: bool,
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

    /// Manda uma mensagem para a execução em curso, sem esperar ela acabar (Alt+Enter no
    /// terminal). A confirmação chega como `Steered`; se o Slim não entregar, `Requeue`.
    pub fn steer(&self, text: String) -> bool {
        self.control.steer(text)
    }

    /// "Tentar de novo" com a conexão pausada (`/retry` no terminal).
    pub fn retry(&self) -> bool {
        self.control.retry()
    }
}

/// Só para fotos de conferência e testes: um "agente" calado que fica trabalhando até `seconds`
/// passarem ou alguém o parar.
pub fn spawn_silent(seconds: u32) -> std::io::Result<RunHandle> {
    crate::slim::spawn_silent(seconds)
}

/// Ao fechar o app: pede o fim de todos de uma vez e espera (no máximo `STOP_GRACE`). Bloqueia,
/// porque depois o processo acaba.
pub fn stop_all_blocking<'a>(handles: impl IntoIterator<Item = &'a RunHandle>) {
    let handles: Vec<&RunHandle> = handles.into_iter().collect();
    for h in &handles {
        h.control.shutdown();
    }
    let deadline = std::time::Instant::now() + STOP_GRACE;
    for h in &handles {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || !h.control.wait_done(left) {
            break;
        }
    }
}

/// Tempo de espera pelo fim do agente.
pub const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

const HOMEBREW_DIRS: [&str; 3] = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"];

/// Pastas onde os instaladores costumam colocar programas. Apps abertos pelo Finder herdam um
/// PATH mínimo, então elas são somadas ao PATH dos comandos que o app roda.
pub fn extra_path_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = crate::util::home_dir() {
        v.extend(
            [
                ".local/bin",
                ".npm-global/bin",
                ".bun/bin",
                ".cargo/bin",
                ".opencode/bin",
                ".volta/bin",
                ".deno/bin",
                "go/bin",
                ".pyenv/shims",
                ".rbenv/shims",
                ".asdf/shims",
                ".local/share/mise/shims",
            ]
            .into_iter()
            .map(|d| home.join(d)),
        );
        // O node do nvm: o de versão mais alta (o nvm não deixa nenhum no PATH sem o shell dele).
        v.extend(newest_nvm_node(&home.join(".nvm/versions/node")));
    }
    v.extend(
        HOMEBREW_DIRS
            .into_iter()
            .chain(["/usr/bin", "/bin", "/usr/sbin", "/sbin"])
            .map(PathBuf::from),
    );
    v
}

/// A pasta `bin` da versão mais alta do node instalada pelo nvm (`v20.11.1` > `v9.0.0`).
fn newest_nvm_node(dir: &Path) -> Option<PathBuf> {
    let version = |name: &str| -> Option<Vec<u64>> {
        name.strip_prefix('v')?
            .split('.')
            .map(|n| n.parse().ok())
            .collect()
    };
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            Some((
                version(&e.file_name().to_string_lossy())?,
                e.path().join("bin"),
            ))
        })
        .filter(|(_, bin)| bin.is_dir())
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, bin)| bin)
}

pub fn child_path_env() -> std::ffi::OsString {
    merged_path(
        None,
        std::env::var_os("PATH").as_deref(),
        &extra_path_dirs(),
    )
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn in_path_with_env(
    bin: &str,
    paths: Option<&std::ffi::OsStr>,
    pathext: Option<&std::ffi::OsStr>,
) -> bool {
    let Some(paths) = paths else {
        return false;
    };
    std::env::split_paths(paths).any(|dir| {
        if is_executable_file(&dir.join(bin)) {
            return true;
        }
        #[cfg(windows)]
        {
            if Path::new(bin).extension().is_none() {
                let raw = pathext
                    .and_then(|s| s.to_str())
                    .unwrap_or(".COM;.EXE;.BAT;.CMD");
                return raw
                    .split(';')
                    .filter(|ext| !ext.trim().is_empty())
                    .any(|ext| {
                        let ext = ext.trim();
                        let name = if ext.starts_with('.') {
                            format!("{bin}{ext}")
                        } else {
                            format!("{bin}.{ext}")
                        };
                        is_executable_file(&dir.join(name))
                    });
            }
        }
        let _ = pathext;
        false
    })
}

/// Há um programa executável com esse nome no `PATH` do app?
pub fn in_path(bin: &str) -> bool {
    in_path_with_env(
        bin,
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("PATHEXT").as_deref(),
    )
}

/// O PATH dos comandos: o do shell de login da pessoa na frente (a ordem dela: Homebrew, nvm e
/// pyenv antes das pastas do sistema, como no terminal), depois o herdado e as pastas extras que
/// faltarem. Sem o do shell, as pastas do Homebrew vêm antes das do sistema (senão o
/// /usr/bin/python3 e o bash 3.2 do macOS ganham). Sem repetir pastas.
pub fn merged_path(
    login: Option<&std::ffi::OsStr>,
    inherited: Option<&std::ffi::OsStr>,
    extra: &[PathBuf],
) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut add = |d: PathBuf| {
        if !d.as_os_str().is_empty() && !dirs.contains(&d) {
            dirs.push(d);
        }
    };
    match login {
        Some(p) => std::env::split_paths(p).for_each(&mut add),
        None => HOMEBREW_DIRS
            .into_iter()
            .map(PathBuf::from)
            .for_each(&mut add),
    }
    if let Some(p) = inherited {
        std::env::split_paths(p).for_each(&mut add);
    }
    extra.iter().cloned().for_each(&mut add);
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Marca que separa o que o shell de login imprime de propósito do que os arquivos dele imprimem.
const SHELL_MARK: &str = "\u{1f}SLIM-DESKTOP\u{1f}";

/// Uma variável de ambiente: nome e valor.
pub type EnvVar = (std::ffi::OsString, std::ffi::OsString);

/// O ambiente inteiro do shell de login da pessoa (`$SHELL -ilc`), como o terminal teria: as
/// chaves dos provedores, os `SLIM_*`, as variáveis que o MCP interpola e as que os comandos do
/// agente usam (JAVA_HOME, GOPATH…). `None` se o shell falhar, não responder em `max` ou devolver
/// algo sem um PATH válido. A saída tem segredos: nada dela vai para log.
#[cfg(unix)]
pub fn login_shell_env(max: std::time::Duration) -> Option<Vec<EnvVar>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let shell = crate::util::user_shell();
    // `env -0`: cada variável termina em NUL, então valores com quebra de linha chegam inteiros.
    let script = format!("printf '{SHELL_MARK}'; /usr/bin/env -0; printf '{SHELL_MARK}'");
    let mut child = Command::new(shell)
        .arg("-ilc")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Lida enquanto o shell roda: um ambiente grande não cabe no buffer do pipe, e o shell travaria
    // esperando alguém ler. A thread só lê o pipe (não lê nem muda o ambiente do processo).
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("slim-desktop-login-env".into())
        .spawn(move || {
            let mut out = Vec::new();
            let _ = tx.send(stdout.read_to_end(&mut out).map(|_| out));
        });
    let until = std::time::Instant::now() + max;
    loop {
        match child.try_wait() {
            Ok(Some(_)) if spawned.is_ok() => break,
            Ok(None) if spawned.is_ok() && std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    // A saída inteira chega quando o pipe fecha; um processo que o shell deixou rodando pode
    // segurá-lo, e aí a leitura fica para trás em vez de travar a abertura do app.
    let wait = until
        .saturating_duration_since(std::time::Instant::now())
        .max(std::time::Duration::from_millis(200));
    let out = rx.recv_timeout(wait).ok()?.ok()?;
    parse_login_env(&out)
}

/// O que o shell de login devolveu: o `env -0` entre as marcas (o resto é o que os arquivos do
/// shell imprimem ao abrir). Cada variável é `NOME=valor` (o valor pode ter `=` e quebras de
/// linha); o PATH precisa existir e ter pastas absolutas.
#[cfg(unix)]
fn parse_login_env(out: &[u8]) -> Option<Vec<EnvVar>> {
    use std::os::unix::ffi::OsStringExt;
    let mark = SHELL_MARK.as_bytes();
    let find = |from: usize| {
        out[from..]
            .windows(mark.len())
            .position(|w| w == mark)
            .map(|i| from + i)
    };
    let start = find(0)? + mark.len();
    // A última marca: um valor que por acaso contenha a marca não corta o ambiente.
    let end = out.windows(mark.len()).rposition(|w| w == mark)?;
    if end < start {
        return None;
    }
    let vars: Vec<EnvVar> = out[start..end]
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let eq = entry.iter().position(|b| *b == b'=')?;
            let (name, value) = (&entry[..eq], &entry[eq + 1..]);
            (!name.is_empty()).then(|| {
                (
                    std::ffi::OsString::from_vec(name.to_vec()),
                    std::ffi::OsString::from_vec(value.to_vec()),
                )
            })
        })
        .collect();
    let path = login_path(&vars)?;
    let ok = !path.is_empty()
        && !path.as_encoded_bytes().contains(&b'\n')
        && std::env::split_paths(path).any(|d| d.is_absolute());
    ok.then_some(vars)
}

/// O PATH do shell de login, se veio.
pub fn login_path(env: &[EnvVar]) -> Option<&std::ffi::OsStr> {
    env.iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.as_os_str())
}

/// Variáveis do shell que descrevem a sessão de terminal dele, não a pessoa: não passam para o
/// app (o PATH tem tratamento próprio, ver `merged_path`).
fn volatile_var(name: &std::ffi::OsStr) -> bool {
    let n = name.to_string_lossy();
    matches!(
        n.as_ref(),
        "PATH" | "PWD" | "OLDPWD" | "SHLVL" | "_" | "TERM" | "TERM_SESSION_ID" | "COLORTERM"
    ) || n.starts_with("TERM_PROGRAM")
        || n.starts_with("ITERM_")
        || n.starts_with("TMUX")
}

/// O que o app recebe do shell de login: as variáveis que ele ainda não tem, menos as da sessão
/// de terminal (`present`: o processo já tem esta).
pub fn login_vars_to_set(
    env: Vec<EnvVar>,
    present: impl Fn(&std::ffi::OsStr) -> bool,
) -> Vec<EnvVar> {
    env.into_iter()
        .filter(|(k, _)| !volatile_var(k) && !present(k))
        .collect()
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

pub use crate::text_util::clip_omitted as clip;

pub(crate) fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").to_string()
}

/// Resumo de uma entrada de ferramenta em uma linha (o comando, o caminho…).
pub fn tool_input_summary(input: &Value) -> String {
    for key in [
        "role",
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
    ] {
        if let Some(v) = input.get(key).and_then(|x| x.as_str()) {
            return first_line(v);
        }
    }
    match input {
        Value::String(s) => first_line(s),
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
    ["todowrite", "update_plan", "write_todos", "todo_write"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

/// Pasta exibida de forma curta (~/...).
pub fn short_path(p: &Path) -> String {
    if let Some(home) = crate::util::home_dir()
        && let Ok(rest) = p.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    p.display().to_string()
}

pub use crate::fmt::{decimal_br, fmt_ms, fmt_secs, int_br};
