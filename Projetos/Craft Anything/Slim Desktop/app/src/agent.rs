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
            assert!(
                choices.contains(&Autonomy::ReadOnly) && choices.contains(&Autonomy::Full),
                "{kind:?}"
            );
            for a in Autonomy::MOCK_ALL {
                assert!(choices.contains(&a.shown_for(kind)), "{kind:?} {a:?}");
            }
            assert_eq!(Autonomy::ReadOnly.shown_for(kind), Autonomy::ReadOnly);
        }
        assert_eq!(Autonomy::Edit.shown_for(AgentKind::Slim), Autonomy::Full);
        assert_eq!(Autonomy::Edit.shown_for(AgentKind::Legacy), Autonomy::Full);
        // O modo Plan é do Slim; onde não existe, vale o mais próximo (só leitura).
        assert_eq!(Autonomy::Plan.shown_for(AgentKind::Slim), Autonomy::Plan);
        assert_eq!(
            Autonomy::Plan.shown_for(AgentKind::Legacy),
            Autonomy::ReadOnly
        );
        assert_eq!(
            Autonomy::Plan.shown_for(AgentKind::Mock),
            Autonomy::ReadOnly
        );
        assert_eq!(
            serde_json::from_str::<Autonomy>(&serde_json::to_string(&Autonomy::Plan).unwrap())
                .unwrap(),
            Autonomy::Plan
        );
        // O modo Code também é só do Slim; nos outros ele é acesso total (o Code tem acesso total).
        assert_eq!(Autonomy::Code.shown_for(AgentKind::Slim), Autonomy::Code);
        assert_eq!(Autonomy::Code.shown_for(AgentKind::Legacy), Autonomy::Full);
        assert_eq!(Autonomy::Code.shown_for(AgentKind::Mock), Autonomy::Full);
        assert_eq!(Autonomy::Code.short(), "Modo Código");
        assert_eq!(serde_json::to_string(&Autonomy::Code).unwrap(), "\"Code\"");
        assert_eq!(
            serde_json::from_str::<Autonomy>("\"Code\"").unwrap(),
            Autonomy::Code
        );
    }

    #[test]
    fn only_the_slim_takes_an_effort_level() {
        assert_eq!(AgentKind::Slim.effort_for(" ultra "), "ultra");
        assert_eq!(AgentKind::Slim.effort_for("off"), "off");
        assert_eq!(AgentKind::effort_label("off"), "Sem raciocínio");
        assert_eq!(AgentKind::Slim.effort_for("high; rm -rf /"), "");
        assert_eq!(AgentKind::Slim.effort_for(""), "");
        assert_eq!(AgentKind::Mock.effort_for("low"), "");
        assert_eq!(AgentKind::Legacy.effort_for("high"), "");
    }

    #[test]
    fn old_files_with_outside_programs_still_load() {
        for old in ["Claude", "Codex", "OpenCode"] {
            assert_eq!(
                serde_json::from_str::<AgentKind>(&format!("\"{old}\"")).unwrap(),
                AgentKind::Legacy,
                "{old}"
            );
        }
        for kind in [AgentKind::Slim, AgentKind::Mock, AgentKind::Legacy] {
            assert_eq!(
                serde_json::from_str::<AgentKind>(&serde_json::to_string(&kind).unwrap()).unwrap(),
                kind
            );
        }
    }

    #[test]
    fn the_command_path_puts_the_login_shell_first_and_homebrew_before_the_system() {
        let p = |dirs: &[&str]| std::env::join_paths(dirs).unwrap();
        let extra = [
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/x/extra"),
        ];
        // Com o shell de login: a ordem dele, depois o herdado e o que faltar, sem repetir.
        let got = merged_path(
            Some(&p(&["/u/.nvm/v20/bin", "/opt/homebrew/bin", "/usr/bin"])),
            Some(&p(&["/usr/bin", "/bin"])),
            &extra,
        );
        assert_eq!(
            got,
            p(&[
                "/u/.nvm/v20/bin",
                "/opt/homebrew/bin",
                "/usr/bin",
                "/bin",
                "/x/extra"
            ])
        );
        // Sem ele (o shell falhou): o Homebrew antes do PATH mínimo do Finder.
        let got = merged_path(
            None,
            Some(&p(&["/usr/bin", "/bin", "/usr/sbin", "/sbin"])),
            &extra,
        );
        let dirs: Vec<PathBuf> = std::env::split_paths(&got).collect();
        let at = |d: &str| dirs.iter().position(|x| x == Path::new(d)).unwrap();
        assert!(
            at("/opt/homebrew/bin") < at("/usr/bin") && at("/usr/local/bin") < at("/bin"),
            "{dirs:?}"
        );
        assert_eq!(
            dirs.iter()
                .filter(|d| *d == Path::new("/opt/homebrew/bin"))
                .count(),
            1
        );
        assert!(!merged_path(None, None, &[]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_login_shell_environment_is_read_between_the_marks() {
        let m = SHELL_MARK;
        let var = |k: &str, v: &str| (std::ffi::OsString::from(k), std::ffi::OsString::from(v));
        // O que os arquivos do shell imprimem antes da marca fica de fora; o `=` e a quebra de
        // linha dentro do valor ficam.
        let out = format!(
            "Bem-vindo!\nLANG=lixo\n{m}PATH=/opt/homebrew/bin:/usr/bin\0LANG=pt_BR.UTF-8\0OPTS=a=b\0NOTA=linha 1\nlinha 2\0sem-igual\0=vazio\0{m}"
        );
        assert_eq!(
            parse_login_env(out.as_bytes()),
            Some(vec![
                var("PATH", "/opt/homebrew/bin:/usr/bin"),
                var("LANG", "pt_BR.UTF-8"),
                var("OPTS", "a=b"),
                var("NOTA", "linha 1\nlinha 2")
            ])
        );
        let env = parse_login_env(format!("{m}PATH=/usr/bin\0{m}\n").as_bytes()).unwrap();
        assert_eq!(login_path(&env), Some(std::ffi::OsStr::new("/usr/bin")));
        // Uma marca dentro de um valor não corta o ambiente (vale a última).
        let inside = parse_login_env(format!("{m}X=a{m}b\0PATH=/bin\0{m}").as_bytes()).unwrap();
        assert_eq!(
            inside,
            vec![var("X", &format!("a{m}b")), var("PATH", "/bin")]
        );
        // Valores que não são UTF-8 chegam como estão.
        let mut raw = format!("{m}PATH=/bin\0BIN=").into_bytes();
        raw.extend_from_slice(&[0xff, 0xfe, 0]);
        raw.extend_from_slice(m.as_bytes());
        assert_eq!(
            parse_login_env(&raw).unwrap()[1].1.as_encoded_bytes(),
            [0xff, 0xfe]
        );
        for bad in [
            String::new(),
            format!("{m}PATH=/usr/bin"),
            format!("{m}X=1\0{m}"),
            format!("{m}PATH=relativo\0{m}"),
            format!("{m}PATH=/a\n/b\0{m}"),
            format!("{m}PATH=\0{m}"),
        ] {
            assert_eq!(parse_login_env(bad.as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn the_app_takes_from_the_login_shell_only_what_it_lacks_and_not_the_terminal_session() {
        let var = |k: &str, v: &str| (std::ffi::OsString::from(k), std::ffi::OsString::from(v));
        let env = vec![
            var("PATH", "/x"),
            var("ANTHROPIC_API_KEY", "segredo"),
            var("SLIM_CONFIG_FILE", "/u/slim.toml"),
            var("JAVA_HOME", "/jdk"),
            var("HOME", "/outra"),
            var("PWD", "/tmp"),
            var("OLDPWD", "/"),
            var("SHLVL", "2"),
            var("_", "/usr/bin/env"),
            var("TERM", "xterm"),
            var("TERM_PROGRAM", "iTerm.app"),
            var("TERM_PROGRAM_VERSION", "3"),
            var("TERM_SESSION_ID", "w0"),
            var("ITERM_PROFILE", "Default"),
            var("COLORTERM", "truecolor"),
            var("TMUX", "/tmp/tmux"),
            var("TMUX_PANE", "%1"),
        ];
        let got = login_vars_to_set(env, |k| k == "HOME");
        let names: Vec<_> = got
            .iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["ANTHROPIC_API_KEY", "SLIM_CONFIG_FILE", "JAVA_HOME"],
            "o que o app já tem fica; a sessão do terminal não vem"
        );
        assert_eq!(got[0].1, "segredo");
    }

    /// O shell de verdade da máquina (sem rede): o ambiente volta com o PATH e com o que o teste
    /// pôs no ambiente do processo filho.
    #[cfg(unix)]
    #[test]
    fn the_real_login_shell_answers_with_its_environment() {
        if std::env::var_os("SLIM_DESKTOP_LOGIN_ENV_CHILD").is_some() {
            let env =
                login_shell_env(std::time::Duration::from_secs(10)).expect("o shell respondeu");
            assert!(login_path(&env).is_some_and(|p| !p.is_empty()));
            assert!(
                env.iter()
                    .any(|(k, v)| k == "SLIM_DESKTOP_LOGIN_ENV_CHILD" && v == "a=b\nc"),
                "o valor com = e quebra de linha chega inteiro"
            );
            return;
        }
        // Em processo próprio, com /bin/sh (sem os arquivos de quem roda o teste).
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "agent::tests::the_real_login_shell_answers_with_its_environment",
                "--exact",
                "--nocapture",
            ])
            .env("SLIM_DESKTOP_LOGIN_ENV_CHILD", "a=b\nc")
            .env("SHELL", "/bin/sh")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn the_newest_nvm_node_wins() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-nvm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for v in ["v9.11.2", "v20.11.1", "v18.19.0", "lixo"] {
            std::fs::create_dir_all(dir.join(v).join("bin")).unwrap();
        }
        std::fs::create_dir_all(dir.join("v22.1.0")).unwrap(); // sem bin: não conta
        assert_eq!(
            newest_nvm_node(&dir),
            Some(dir.join("v20.11.1").join("bin"))
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(newest_nvm_node(&dir), None);
    }

    #[test]
    fn clip_respects_char_boundaries() {
        let s = "ááááá";
        assert!(clip(s, 3).starts_with('á'));
        assert_eq!(clip("abc", 10), "abc");
    }

    fn req(cwd: PathBuf, prompt: &str) -> RunRequest {
        RunRequest {
            kind: AgentKind::Mock,
            cwd,
            prompt: prompt.into(),
            resume: None,
            model: String::new(),
            effort: String::new(),
            autonomy: Autonomy::Edit,
            swarm: None,
            provider: String::new(),
            show_thinking: true,
            anthropic_fast: false,
            local_session_key: None,
        }
    }

    #[test]
    fn mock_agent_runs_end_to_end() {
        let handle = spawn(req(std::env::temp_dir(), "teste\nsegunda linha")).unwrap();
        let events: Vec<_> = handle.rx.iter().collect();
        assert!(events.contains(&AgentEvent::SessionId("mock-session-1".into())));
        assert!(events.contains(&AgentEvent::Text("Recebi: teste".into())));
        assert!(events.contains(&AgentEvent::ToolEnd {
            id: "t1".into(),
            output: "Cargo.toml\nsrc".into(),
            is_error: false
        }));
        assert!(matches!(
            events.last(),
            Some(AgentEvent::Exited { code: Some(0), .. })
        ));
    }

    #[test]
    fn stop_all_blocking_ends_every_agent() {
        let a = spawn_silent(60).unwrap();
        let b = spawn_silent(60).unwrap();
        let t = std::time::Instant::now();
        stop_all_blocking([&a, &b]);
        assert!(
            t.elapsed() < std::time::Duration::from_secs(2),
            "o agente calado atende na hora"
        );
        assert!(a.control.is_done() && b.control.is_done());
    }

    #[test]
    fn spawn_refuses_missing_folder() {
        assert!(spawn(req(PathBuf::from("/caminho/que/nao/existe"), "")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn in_path_requires_executable_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::util::TestDir::new("agent-in-path");
        let bin_path = dir.join("my-cli");
        std::fs::write(&bin_path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let path_env = std::ffi::OsString::from(dir.path());
        assert!(!in_path_with_env("my-cli", Some(&path_env), None));

        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(in_path_with_env("my-cli", Some(&path_env), None));
    }
}
