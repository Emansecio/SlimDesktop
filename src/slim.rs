//! Harness nativo: o Slim roda dentro do processo do Slim Desktop, sem CLI nem processo filho.
//! Usa a mesma inicialização do Slim no terminal (config, login guardado com renovação de
//! OAuth, sessões duráveis em `.slim/sessions`) e traduz os eventos dele para a conversa.
//!
//! Cada conversa tem um motor vivo (o mesmo `run_worker` do terminal), dono de uma thread que
//! o guarda enquanto ele vive: as mensagens seguintes vão para ele. Assim os jobs em segundo
//! plano, o MCP, o LSP e o raciocínio do provedor seguem de uma mensagem para a outra, e um job
//! que termina com a conversa parada acorda o agente como no terminal.

use crate::agent::{AgentEvent, AgentKind, AskKind, Autonomy, MAX_TOOL_OUTPUT, Reply, RunHandle, RunRequest, STOP_GRACE, SwarmRun, int_br};
use slim_core::OperatingMode;
use slim_core::runtime::ShellJobInfo;
pub use slim_core::runtime::{SubagentInfo, SubagentStatus, SubagentStep};
use slim_tui::api::{ContentHandle, ContentRequestId, InteractionRequestId, McpServerView, McpStatusView, PageCursor, PromptAdmission, PromptGeneration, PromptId, PromptOrigin, ReasoningEffort, UiChannels, UiCommand, UiEvent, WakeSignal};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SendError, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

/// Depois de recusar a mensagem, o Slim explica o motivo logo em seguida; espera-se isto por ele.
const REFUSAL_WAIT: Duration = Duration::from_millis(500);
/// Teto da espera de um motor parado (acorda já pelo `WakeSignal`, e na hora certa dos prazos de
/// ociosidade: ver `idle_wait`). Só uma rede de segurança: um motor parado não precisa acordar
/// dez vezes por segundo para conferir prazos de segundos e de minutos.
const IDLE_WAIT_MAX: Duration = Duration::from_secs(2);
/// Motor parado e sem job rodando fecha depois disto (a próxima mensagem retoma a sessão).
const IDLE_LIFE: Duration = Duration::from_secs(15 * 60);
/// Depois que um job termina, o motor parado espera isto antes de poder fechar: o Slim avisa os
/// jobs a cada 1 s e acorda o agente a cada 0,5 s, e o fim do job só chega ao modelo por esse
/// despertar (fechar antes perde o resultado).
const WAKE_GRACE: Duration = Duration::from_secs(3);
/// Motores parados ao mesmo tempo, no máximo: passou disto, fecha o mais antigo sem job.
const MAX_IDLE: usize = 6;
/// Quanto se espera o motor antigo de uma conversa fechar antes de abrir outro no mesmo arquivo.
const HANDOFF_WAIT: Duration = Duration::from_secs(10);
/// Quanto o fim da resposta espera a saída completa das ferramentas chegar.
const PAGE_WAIT: Duration = Duration::from_secs(2);
/// Teto do que se lê da saída completa de uma ferramenta: o mesmo que o Slim guarda dela (2 MiB,
/// em páginas de 16 KiB). Lê-se até o fim de verdade porque a exibição guarda o começo e o fim
/// (`Page`): parando antes, o "fim" mostrado era o meio da saída, e o erro costuma estar no fim.
/// A memória não cresce com isso: de cada página só ficam as pontas.
const PAGE_CAP: usize = 2 * 1024 * 1024;
/// Teto da espera normal por evento no loop event-driven do host (acorda já pelo `WakeSignal`).
const DRIVE_WAIT_MAX: Duration = Duration::from_millis(250);
const DRIVE_DEADLINE_CAP: Duration = Duration::from_millis(50);
/// Aviso do Slim quando a caixa de mensagens em trânsito está cheia.
const STEER_LIMIT: &str = "Limite de mensagens em trânsito atingido";
/// Resposta de uma pergunta que a pessoa não respondeu (o Slim não aceita pergunta recusada).
const DECLINED: &str = "The user chose not to answer this question.";
/// Quanto se espera o Slim confirmar o modo e as imagens antes de mandar a mensagem.
const GATE_WAIT: Duration = Duration::from_secs(5);
/// Imagens por mensagem, no máximo (o limite do Slim).
const MAX_IMAGES: usize = 8;
/// Recusas do Slim quando ele já trabalha numa execução que começou sozinho (um job acordou o
/// agente no mesmo instante em que a mensagem chegou): a mensagem vai quando essa acabar.
const BUSY_PROMPT: &str = "Aguarde ou cancele a execução antes de enviar um prompt";
const BUSY_MODE: &str = "Aguarde ou cancele a execução antes de trocar o modo";
const BUSY: &str = "Já há uma execução ativa";
/// Aviso do Slim quando um job que terminou acorda o agente.
const JOB_WAKE: &str = "Job em segundo plano concluído";
/// Avisos do Slim depois de `/mcp trust` e `/mcp untrust`: o LSP só relê a confiança ao abrir.
const TRUST_CHANGED: [&str; 2] = ["mcp: projeto confiável", "mcp: projeto marcado como nunca confiar"];
/// Extensões que o Slim manda ao modelo como imagem (as mesmas do `--image` e do `/image`).
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// Quanto o motor aberto sem mensagem espera o Slim retomar a sessão (ele lê e confere o arquivo
/// inteiro; numa conversa longa leva alguns segundos).
const RESUME_WAIT: Duration = Duration::from_secs(20);
/// Retomada confirmada: quanto ainda se espera o aviso que fecha a retomada (os avisos dela vêm
/// antes dele, e nenhum deve cair no que vem depois).
const RESUMED_WAIT: Duration = Duration::from_secs(1);
/// O aviso do Slim que fecha a retomada pelo `ResumeSession`.
const RESUMED: &str = "Sessão retomada. Envie um prompt para continuar.";
/// Recusas do Slim ao `ResumeSession` (o motor segue sem a sessão, e a próxima mensagem abriria
/// outra): o começo de cada aviso.
const RESUME_REFUSALS: [&str; 5] = ["Identificador de sessão inválido", "Sessão não encontrada neste diretório", "A sessão está em uso por outro processo", "Sessão não pode ser retomada", "A sessão não tem conversa concluída para retomar"];
/// O Slim abriu uma sessão nova no motor de uma conversa que já tinha a dela.
const SESSION_FORKED: &str = "O Slim abriu uma sessão nova no lugar da desta conversa (a retomada não valeu). O Slim desta conversa fechou para não seguir sem o histórico; mande de novo para ele reabrir a sessão dela.";
/// O Slim abriu sem login para o provedor do motor.
const NO_PROVIDER: &str = "No provider connected. Use /login.";
/// O mesmo para a pessoa (o app confere de novo os logins quando ele aparece).
pub const NO_PROVIDER_PT: &str = "O Slim desta conversa abriu sem o login do provedor dela. Confira o provedor em Configurações → Provedores e mande de novo: a próxima mensagem abre o Slim com o login guardado.";
/// Jobs que terminaram guardados por motor, os mais recentes (o `/jobs` do terminal mostra todos
/// os da sessão enquanto ela vive).
const JOB_HISTORY: usize = 20;

/// Confirmação de troca de modelo emitida pelo CLI no terminal (suprimida na conversa gráfica).
const MODEL_APPLIED_PREFIX: &str = "Modelo aplicado nesta sessão";

#[derive(Default)]
struct DoneSignal {
    mu: Mutex<bool>,
    cv: Condvar,
}

impl DoneSignal {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn mark_done(&self) {
        let mut done = self.mu.lock().unwrap_or_else(|p| p.into_inner());
        if !*done {
            *done = true;
            self.cv.notify_all();
        }
    }

    fn is_done(&self) -> bool {
        *self.mu.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn wait_timeout(&self, max: Duration) -> bool {
        let until = Instant::now() + max;
        let mut done = self.mu.lock().unwrap_or_else(|p| p.into_inner());
        while !*done {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let (guard, res) = self.cv.wait_timeout(done, left).unwrap_or_else(|p| p.into_inner());
            done = guard;
            if res.timed_out() && !*done && Instant::now() >= until {
                return false;
            }
        }
        true
    }
}

enum Ctl {
    Cancel,
    Shutdown,
    /// A pessoa respondeu a um pedido (id do pedido).
    Reply(String, Reply),
    /// Mensagem para a execução em curso: o Slim entrega na próxima pausa entre turnos.
    Steer(String),
    /// "Tentar de novo" com a conexão pausada.
    Retry,
}

/// O que a interface pode pedir a uma execução nativa.
pub struct Control {
    tx: Option<Sender<Ctl>>,
    done: Arc<DoneSignal>,
    wake: Arc<Mutex<Option<WakeSignal>>>,
}

impl Control {
    fn notify_wake(&self) {
        if let Some(wake) = lock(&self.wake).as_ref() {
            wake.notify();
        }
    }

    fn send_ctl(&self, msg: Ctl) -> bool {
        let ok = self.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok());
        if ok {
            self.notify_wake();
        }
        ok
    }

    /// Interrompe a execução em curso (o Slim fecha o turno e guarda a sessão).
    pub fn cancel(&self) {
        let _ = self.send_ctl(Ctl::Cancel);
    }

    /// Ao fechar o app ou apagar a conversa: interrompe e desliga o motor.
    pub fn shutdown(&self) {
        let _ = self.send_ctl(Ctl::Shutdown);
    }

    /// Entrega a resposta da pessoa a um pedido em aberto.
    pub fn reply(&self, id: &str, reply: Reply) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Reply(id.to_string(), reply))
    }

    /// Manda uma mensagem para a execução em curso sem esperar ela acabar.
    pub fn steer(&self, text: String) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Steer(text))
    }

    /// Pede ao Slim para tentar de novo a conexão pausada.
    pub fn retry(&self) -> bool {
        !self.is_done() && self.send_ctl(Ctl::Retry)
    }

    pub fn is_done(&self) -> bool {
        self.done.is_done()
    }

    pub(crate) fn wait_done(&self, max: Duration) -> bool {
        self.done.wait_timeout(max)
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        drop(self.tx.take());
        self.notify_wake();
    }
}

/// Arquivo da sessão durável do Slim dentro do projeto. O id vem do próprio Slim; qualquer
/// coisa fora de letras, números, "-" e "_" é recusada para não sair da pasta de sessões.
pub fn session_path(cwd: &Path, id: &str) -> Option<PathBuf> {
    let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| cwd.join(".slim").join("sessions").join(format!("{id}.jsonl")))
}

/// Regra de um agente de swarm só leitura. No só leitura o Slim não oferece ferramentas MCP, e
/// sem elas o agente não fala com o quadro: ele roda no automático e recebe a regra a cada mensagem.
const SWARM_READ_ONLY: &str = "You are a read-only member of this swarm: do not create, edit, move or delete files, and do not run commands that change the project or anything outside it. Read, run checks and report on the board.";
/// A mesma regra no modo Planejar: o swarm também roda no automático (o quadro precisa do MCP).
const SWARM_PLAN: &str = "You are a planning-only member of this swarm: investigate, but do not create, edit, move or delete files, and do not run commands that change the project or anything outside it. Publish the plan on the board.";

/// O texto que o agente recebe. As instruções do papel de um agente de swarm abrem a primeira
/// mensagem da conversa (nas seguintes a conversa retomada já as tem).
pub fn prompt_text(req: &RunRequest) -> String {
    let Some(sw) = &req.swarm else { return req.prompt.clone() };
    let mut out = String::new();
    if req.resume.is_none() && !sw.system_prompt.is_empty() {
        out.push_str(&sw.system_prompt);
        out.push_str("\n\n---\n\n");
    }
    // No motor nativo Slim, `ReadOnly`/`Plan` usam os modos reais do runtime com `slim_swarm`
    // na allowlist (`mcp_readonly_allowlist`); os CLIs legados continuam recebendo a regra no texto.
    let rule = if req.kind == AgentKind::Slim {
        None
    } else {
        match req.autonomy {
            Autonomy::ReadOnly => Some(SWARM_READ_ONLY),
            Autonomy::Plan => Some(SWARM_PLAN),
            Autonomy::Edit | Autonomy::Full | Autonomy::Code => None,
        }
    };
    if let Some(rule) = rule {
        out.push_str(rule);
        out.push_str("\n\n");
    }
    out.push_str(&req.prompt);
    out
}

/// O modo do Slim para a mensagem: só leitura, plano, código (acesso total por programas) ou
/// automático (edita e roda comandos). No swarm, `ReadOnly`/`Plan` rodam nativamente com
/// `slim_swarm` liberado na allowlist.
fn mode_of(req: &RunRequest) -> OperatingMode {
    engine_mode(req.autonomy, req.swarm.is_some())
}

/// O modo do Slim para uma conversa com esta autonomia (`swarm`: é agente de um swarm).
pub fn engine_mode(autonomy: Autonomy, swarm: bool) -> OperatingMode {
    match autonomy {
        Autonomy::ReadOnly => OperatingMode::ReadOnly,
        Autonomy::Plan => OperatingMode::Plan,
        Autonomy::Code if swarm => OperatingMode::Auto,
        Autonomy::Code => OperatingMode::Code,
        Autonomy::Edit | Autonomy::Full => OperatingMode::Auto,
    }
}

fn swarm_dir_member(sw: &SwarmRun) -> Option<(PathBuf, &str)> {
    if let Some(pos) = sw.args.iter().position(|a| a == "--swarm-mcp")
        && let (Some(dir), Some(member)) = (sw.args.get(pos + 1), sw.args.get(pos + 2))
    {
        return Some((PathBuf::from(dir), member.as_str()));
    }
    if sw.args.len() >= 2 {
        let dir = &sw.args[sw.args.len() - 2];
        let member = &sw.args[sw.args.len() - 1];
        if !dir.starts_with('-') && !member.is_empty() && !member.starts_with('-') {
            return Some((PathBuf::from(dir), member.as_str()));
        }
    }
    None
}

/// O que a mensagem leva além do texto: as imagens (`@caminho` de png, jpg, jpeg, gif ou webp
/// que existe, absoluto ou relativo à pasta) saem do texto, que fica com "[imagem: nome]" no
/// lugar, e vão como imagem; os outros `@` ficam (o Slim anexa o conteúdo dos arquivos do
/// projeto). `notes`: anexos que o Slim não vai anexar, para a pessoa saber.
#[derive(Debug, Default, PartialEq)]
struct Attachments {
    images: Vec<PathBuf>,
    text: String,
    notes: Vec<String>,
}

fn is_image_path(p: &str) -> bool {
    Path::new(p).extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn resolve_in(cwd: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
}

/// Espaços depois de um `@` em que ainda se procura o fim de um caminho (nomes com espaço).
const MAX_PATH_SPACES: usize = 8;

/// Pontuação que fica fora do caminho no fim de um `@` (a mesma regra do Slim: "@a.png," é "a.png").
fn trailing_punctuation(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'')
}

fn split_attachments(cwd: &Path, prompt: &str) -> Attachments {
    let mut out = Attachments::default();
    let root = cwd.canonicalize().ok();
    let mut kept = 0;
    let mut text = String::with_capacity(prompt.len());
    let mut prev: Option<char> = None;
    for (i, c) in prompt.char_indices() {
        // Onde o Slim reconhece um `@`: no começo, depois de espaço ou de um sinal que abre.
        let starts = c == '@' && prev.is_none_or(|b| b.is_whitespace() || matches!(b, '(' | '[' | '{' | '<' | '"' | '\'' | '`')) && i >= kept;
        prev = Some(c);
        if !starts {
            continue;
        }
        let rest = &prompt[i + 1..];
        // Fins possíveis do caminho: cada espaço (o nome pode ter espaços) e o fim do texto,
        // cada um também sem a pontuação final.
        let ends: Vec<usize> = rest.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(j, _)| j).take(MAX_PATH_SPACES).chain(std::iter::once(rest.len())).collect();
        let found = ends.iter().filter(|&&e| e > 0).find_map(|&e| {
            let mut cand = &rest[..e];
            loop {
                if resolve_in(cwd, cand).is_file() {
                    return Some(cand.len());
                }
                match cand.strip_suffix(trailing_punctuation) {
                    Some(shorter) if !shorter.is_empty() => cand = shorter,
                    _ => return None,
                }
            }
        });
        let Some(end) = found else { continue };
        let token = &rest[..end];
        let path = resolve_in(cwd, token);
        if is_image_path(token) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| token.to_string());
            text.push_str(&prompt[kept..i]);
            text.push_str(&format!("[imagem: {name}]"));
            kept = i + 1 + end;
            out.images.push(path);
            continue;
        }
        // O Slim só anexa o conteúdo de um arquivo do projeto, pelo caminho relativo e sem espaço.
        let inside = !Path::new(token).is_absolute() && root.as_ref().zip(path.canonicalize().ok()).is_some_and(|(r, p)| p.starts_with(r));
        if !inside {
            out.notes.push(format!("{token} está fora da pasta do projeto (ou é um caminho absoluto): o Slim só anexa arquivos do projeto, então o modelo recebe só o caminho."));
        } else if token.contains(char::is_whitespace) {
            out.notes.push(format!("{token} tem espaço no nome: o Slim não anexa esse arquivo, então o modelo recebe só o caminho."));
        }
    }
    text.push_str(&prompt[kept..]);
    out.text = text.trim().to_string();
    out
}

/// A mensagem leva algo que o Slim só anexa no começo de uma resposta: uma imagem (`@` de imagem
/// que existe) ou um `@arquivo` do projeto. Mandada no meio de uma execução, o modelo receberia
/// só o caminho. Lê o disco.
pub fn carries_attachments(cwd: &Path, text: &str) -> bool {
    text.contains('@') && (!split_attachments(cwd, text).images.is_empty() || !slim_core::mention_specs_in_prompt(cwd, text).is_empty())
}

/// Resumo estruturado recuperado de um checkpoint `SpeculativeCompaction` ou
/// `DurableRecord::Compaction` persistido no JSONL da sessão Slim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHandoffSummary {
    pub summary: String,
    pub read_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub is_speculative: bool,
}

/// Lê o JSONL da sessão Slim e retorna o checkpoint de compactação mais recente
/// (preferindo o `SpeculativeCompaction` em `compaction.speculative.v1/latest`
/// quando mais novo que qualquer compactação aplicada).
pub fn session_handoff_summary(cwd: &Path, session_id: &str) -> Option<SessionHandoffSummary> {
    if session_id.trim().is_empty() {
        return None;
    }
    let path = session_path(cwd, session_id)?;
    let preflight = slim_core::session::preflight_session(&path).ok()?;
    for record in preflight.records.iter().rev() {
        match record {
            slim_core::session::DurableRecord::Fact { fact, .. }
                if fact.namespace == "compaction.speculative.v1" && fact.key == "latest" =>
            {
                if let Ok(spec) =
                    serde_json::from_value::<slim_core::context::SpeculativeCompaction>(fact.value.clone())
                {
                    if !spec.summary.trim().is_empty() {
                        return Some(SessionHandoffSummary {
                            summary: spec.summary,
                            read_files: spec.read_files,
                            modified_files: spec.modified_files,
                            is_speculative: true,
                        });
                    }
                }
            }
            slim_core::session::DurableRecord::Compaction { checkpoint, .. } => {
                if !checkpoint.summary.trim().is_empty() {
                    return Some(SessionHandoffSummary {
                        summary: checkpoint.summary.clone(),
                        read_files: checkpoint.read_files.clone(),
                        modified_files: checkpoint.modified_files.clone(),
                        is_speculative: false,
                    });
                }
            }
            _ => {}
        }
    }
    None
}

/// Confere as imagens da mensagem antes de mandar (o Slim só avisaria e mandaria sem elas).
fn check_images(cwd: &Path, prompt: &str) -> Result<(), String> {
    let images = split_attachments(cwd, prompt).images;
    if images.len() > MAX_IMAGES {
        return Err(format!("Cada mensagem leva no máximo {MAX_IMAGES} imagens (esta tem {})", images.len()));
    }
    let mib = slim_cli::MAX_IMAGE_BYTES / (1024 * 1024);
    for p in &images {
        let shown = p.display();
        let meta = std::fs::symlink_metadata(p).map_err(|e| format!("Não consegui ler a imagem {shown}: {e}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("A imagem {shown} precisa ser um arquivo comum (não um atalho)"));
        }
        if meta.len() == 0 {
            return Err(format!("A imagem {shown} está vazia"));
        }
        if meta.len() > slim_cli::MAX_IMAGE_BYTES {
            return Err(format!("A imagem {shown} passa de {mib} MiB, o limite do Slim"));
        }
    }
    Ok(())
}

/// Impressão dos `slim.toml` (o pessoal e o do projeto) quando o motor abriu: o Slim lê a
/// configuração, o MCP e o LSP uma vez, ao abrir (como o terminal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ConfigStamp([Option<(SystemTime, u64)>; 2]);

fn config_stamp(cwd: &Path) -> ConfigStamp {
    let of = |p: Option<PathBuf>| p.and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
    ConfigStamp([of(slim_cli::global_config_path()), of(Some(slim_cli::project_config_path(cwd)))])
}

/// O servidor do quadro no formato do `--mcp-config` do Slim. Os valores são TOML: uma string
/// JSON é uma string TOML válida (aspas, barras e controles escapados do mesmo jeito).
fn mcp_toml(sw: &SwarmRun) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let args = sw.args.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ");
    // `direct`: as ferramentas aparecem com nome próprio (`mcp__<servidor>__board_post`), sem
    // passar pela ferramenta genérica `mcp`.
    format!("[mcp.servers.{}]\ncommand = {}\nargs = [{args}]\nexposure = \"direct\"\ndescription = \"The shared board of this Slim Desktop swarm\"\n", q(&sw.server), q(&sw.command))
}

/// Arquivo do `--mcp-config` usado apenas em testes legados; motores ao vivo rodam MCP in-process.
#[cfg(test)]
struct McpFile(PathBuf);

#[cfg(test)]
impl McpFile {
    fn write(sw: &SwarmRun) -> std::io::Result<McpFile> {
        use std::io::Write;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut tries = 0;
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("slim-desktop-swarm-{}-{n}.toml", std::process::id()));
            // `create_new`: nunca escreve por cima de um arquivo (ou link) que já estava lá.
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let file = McpFile(path);
                    f.write_all(mcp_toml(sw).as_bytes())?;
                    return Ok(file);
                }
                // Sobra de outro processo com o mesmo número: tenta o próximo nome.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 64 => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
impl Drop for McpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Opções do Slim para abrir um motor. O valor de `--prompt` nunca é lido como opção; ele só
/// existe porque o Slim exige um ao retomar: a mensagem em si vai pelo `PreparePrompt` (ver
/// `Host::send_prompt`). `mcp_config`: o arquivo com o servidor do quadro (agentes de swarm).
pub fn build_args(req: &RunRequest, mcp_config: Option<&Path>) -> Result<Vec<String>, String> {
    let mut a = Vec::new();
    let text = prompt_text(req);
    if req.resume.is_some() || !text.is_empty() {
        a.push("--prompt".to_string());
        a.push(text);
    }
    match mode_of(req) {
        OperatingMode::ReadOnly => a.push("--read-only".into()),
        OperatingMode::Plan => a.push("--plan".into()),
        OperatingMode::Code => a.push("--code".into()),
        OperatingMode::Auto => {}
    }
    let model = req.model.trim();
    if !model.is_empty() {
        a.push("--model".into());
        a.push(model.into());
    }
    let effort = AgentKind::Slim.effort_for(&req.effort);
    if !effort.is_empty() {
        a.push("--effort".into());
        a.push(effort.into());
    }
    // O resumo do raciocínio é uma preferência à parte do esforço: desligado, o modelo pensa
    // igual, mas o texto não volta e a resposta começa mais cedo.
    a.push("--thinking-display".into());
    a.push(if req.show_thinking { "summarized" } else { "omitted" }.into());
    // O provedor da conversa, e não o que estiver ativo no Slim quando o motor abrir (outra
    // conversa pode ter trocado nesse meio-tempo).
    let provider = req.provider.trim();
    if !provider.is_empty() {
        a.push("--provider".into());
        a.push(provider.into());
    }
    if let Some(id) = &req.resume {
        let path = session_path(&req.cwd, id).ok_or_else(|| format!("id de sessão do Slim inválido: {id}"))?;
        a.push("--resume".into());
        a.push(path.to_string_lossy().into_owned());
    }
    // Somado aos servidores que a pessoa já tem, só neste motor.
    if let Some(path) = mcp_config {
        a.push("--mcp-config".into());
        a.push(path.to_string_lossy().into_owned());
    }
    Ok(a)
}

/// O que separa um motor de outro na mesma conversa: trocar qualquer um destes abre um motor novo
/// (o modo só leitura não entra: troca no motor vivo antes da mensagem).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct EngineKey {
    model: String,
    effort: String,
    provider: String,
    board: Option<String>,
    thinking: bool,
}

impl EngineKey {
    fn of(req: &RunRequest) -> Self {
        EngineKey { model: req.model.trim().to_string(), effort: AgentKind::Slim.effort_for(&req.effort).to_string(), provider: req.provider.clone(), board: req.swarm.as_ref().map(mcp_toml), thinking: req.show_thinking }
    }
}

/// Um motor do Slim. Os campos caem nesta ordem: primeiro as filas de eventos (o worker que
/// estiver mandando evento numa fila cheia não trava, porque a fila deixa de existir), depois o
/// runtime (pede o fim e espera a thread dele) e por último o arquivo do quadro.
struct Engine {
    channels: UiChannels,
    _runtime: slim_cli::TuiRuntimeHandle,
}

/// O que se manda para o motor de uma conversa. `base`: o pedido com o modelo, o provedor e a
/// pasta da conversa, para abrir um motor quando ela não tem um.
enum HostMsg {
    /// Mais uma mensagem da pessoa.
    Prompt { req: RunRequest, sub: Sub },
    /// `/compact`.
    Compact { base: RunRequest, instructions: String, sub: Sub },
    /// `!comando` da pessoa: roda no shell do projeto e a saída vai com a mensagem seguinte.
    Shell { base: RunRequest, command: String, sub: Sub },
    /// Um comando que o Slim atende em qualquer fase (`/mcp`, `!&`, os jobs), sem execução. A
    /// resposta chega como `Notice`. `base`: para abrir um motor que retoma a sessão quando a
    /// conversa não tem um (sem ele, só o motor vivo atende). `mode`: o modo que o comando pede
    /// (o Slim só controla jobs e roda `!&` no automático); o motor parado troca antes.
    Command { base: Option<RunRequest>, command: UiCommand, mode: Option<OperatingMode> },
    /// O modo da conversa mudou: o motor parado troca já (um job que acordar o agente roda nele).
    Mode(OperatingMode),
    /// Só aquece o motor retomando a sessão sem rodar nenhuma mensagem.
    Prewarm,
    Shutdown,
}

impl HostMsg {
    fn base(&self) -> Option<&RunRequest> {
        match self {
            HostMsg::Prompt { req, .. } => Some(req),
            HostMsg::Compact { base, .. } | HostMsg::Shell { base, .. } => Some(base),
            HostMsg::Command { base, .. } => base.as_ref(),
            HostMsg::Mode(_) | HostMsg::Prewarm | HostMsg::Shutdown => None,
        }
    }

    fn sub(&self) -> Option<&Sub> {
        match self {
            HostMsg::Prompt { sub, .. } | HostMsg::Compact { sub, .. } | HostMsg::Shell { sub, .. } => Some(sub),
            HostMsg::Command { .. } | HostMsg::Mode(_) | HostMsg::Prewarm | HostMsg::Shutdown => None,
        }
    }

    /// Não deu para entregar: quem mandou recebe o motivo e o fim. Um comando sem execução recebe
    /// o motivo como aviso na conversa.
    fn refuse(self, why: &str) {
        match self {
            HostMsg::Prompt { sub, .. } | HostMsg::Compact { sub, .. } | HostMsg::Shell { sub, .. } => {
                sub.say(AgentEvent::Error(why.into()));
                sub.finish(Some(0));
            }
            HostMsg::Command { base: Some(base), .. } => {
                if let Some(id) = base.resume {
                    lock(&NOTICES).push((base.cwd, id, Notice::Text { text: why.into(), is_error: true }));
                    crate::agent::wake();
                }
            }
            HostMsg::Command { base: None, .. } | HostMsg::Mode(_) | HostMsg::Prewarm | HostMsg::Shutdown => {}
        }
    }
}

/// Um motor vivo, como os outros o veem.
#[derive(Default)]
struct HostEntry {
    /// `None`: o motor está fechando e não aceita mais nada.
    tx: Option<Sender<HostMsg>>,
    /// Sinal do motor para acordar o host imediatamente ao enviar `HostMsg`.
    wake: Option<WakeSignal>,
    /// Os comandos que o Slim atende em qualquer fase (jobs, MCP), direto para o motor.
    commands: Option<Sender<UiCommand>>,
    key: EngineKey,
    cwd: PathBuf,
    /// Sessão do Slim, quando ele já disse qual é.
    session: Option<String>,
    /// Parado desde quando (`None`: trabalhando).
    idle_since: Option<Instant>,
    /// Último contato com o provedor (fim de turno ou ping de keep-alive).
    last_provider_activity: Option<Instant>,
    /// Último `UiCommand::CacheKeepAlive` enviado a este motor.
    last_keep_alive: Option<Instant>,
    /// Espelho escalar do tamanho do prefixo em KV-cache para pontuar evicção no `POOL`
    /// sem travar `LIVE_CONTEXT` dentro de `POOL`.
    cached_prefix_tokens: u64,
    /// Sessão promovida para proteção após `provider_eviction_or_ttl_expired`.
    keep_alive_promoted: bool,
    /// Comandos em segundo plano rodando.
    jobs: usize,
    /// Os mesmos, com o que cada um roda, e quando a lista chegou.
    job_list: Vec<ShellJobInfo>,
    job_seen: Option<Instant>,
    /// Os que já terminaram, do mais recente ao mais antigo (até `JOB_HISTORY`): a saída deles
    /// ainda pode ser vista enquanto o motor vive.
    job_done: Vec<ShellJobInfo>,
    /// Quando um job terminou por último: o despertar do agente ainda pode vir (ver `WAKE_GRACE`).
    job_ended: Option<Instant>,
    /// A saída de um `!comando` espera a próxima mensagem dentro do motor (some se ele fechar).
    shell_notes: bool,
    /// O login mudou: fecha assim que ficar parado sem job.
    stale: bool,
    /// O Slim abriu sem login para o provedor do motor: a próxima mensagem abre outro.
    no_login: bool,
    /// O login do provedor do motor mudou enquanto ele trabalhava ou tinha job rodando.
    relogin: bool,
    /// A configuração quando o motor abriu, e a última que só recarregou o MCP (com job rodando).
    config: ConfigStamp,
    refreshed: Option<ConfigStamp>,
    done: Arc<DoneSignal>,
}

/// O motor pode fechar sem perder nada: nenhum job rodando, nenhum que acabou de terminar (o
/// despertar dele pode estar a caminho) e nenhuma saída de `!` esperando a próxima mensagem.
fn closable(e: &HostEntry) -> bool {
    e.jobs == 0 && !e.shell_notes && e.job_ended.is_none_or(|t| t.elapsed() > WAKE_GRACE)
}

/// O motor vivo da conversa atende a mensagem com `key` (modelo, esforço, provedor e quadro) e a
/// configuração `config`: mesma chave, ainda com login que vale (nem aberto sem login, nem com a
/// chave de API que trocaram; no terminal o /login troca a chave no motor vivo) e o `slim.toml`
/// igual ou jobs e saída de `!` que são dele (fica por eles e só recarrega o MCP).
fn serves_prompt(e: &HostEntry, key: &EngineKey, config: ConfigStamp) -> bool {
    e.key == *key && !e.no_login && !keeps_old_key(e) && (e.config == config || e.jobs > 0 || e.shell_notes)
}

/// O login do provedor do motor mudou e ele manda a chave de API que leu ao abrir (o login OAuth
/// ele relê do arquivo a cada mensagem): só um motor novo usa a chave nova.
fn keeps_old_key(e: &HostEntry) -> bool {
    e.relogin && crate::accounts::by_key(&e.key.provider).is_some_and(|p| crate::accounts::meta(p).oauth.is_none())
}

/// O motor parado desde `since` fecha agora: por ociosidade (contada também desde o fim do último
/// job) ou porque o login mudou.
fn idle_expired(e: &HostEntry, since: Instant) -> bool {
    let from = e.job_ended.map_or(since, |t| t.max(since));
    e.tx.is_some() && closable(e) && (e.stale || from.elapsed() > IDLE_LIFE)
}

/// Quanto o motor parado desde `since` pode dormir sem perder a hora de `idle_expired`: até o
/// próximo prazo dele (o fim do `WAKE_GRACE` ou do `IDLE_LIFE`), nunca além de `IDLE_WAIT_MAX`.
fn idle_wait(e: &HostEntry, since: Instant, now: Instant) -> Duration {
    // Os prazos comparam com `>`: acorda um pouco depois da hora, não em cima dela.
    const AFTER: Duration = Duration::from_millis(5);
    let grace = e.job_ended.map(|t| t + WAKE_GRACE);
    let life = e.job_ended.map_or(since, |t| t.max(since)) + IDLE_LIFE;
    // Sem o login mudado, o `IDLE_LIFE` conta do fim do último job: vence sempre depois do `WAKE_GRACE`.
    let next = match (e.stale, grace) {
        (true, Some(g)) => g,
        (true, None) => return IDLE_WAIT_MAX,
        (false, _) => life,
    };
    match next.saturating_duration_since(now) {
        // O prazo já passou e o motor fica por outro motivo (job rodando, saída de `!` esperando).
        d if d.is_zero() => IDLE_WAIT_MAX,
        d => (d + AFTER).min(IDLE_WAIT_MAX),
    }
}

/// A lista nova dos jobs do motor (a do Slim traz também os que terminaram, na ordem em que
/// começaram); quando um deixa de rodar, marca a hora (ver `WAKE_GRACE`).
fn note_jobs(e: &mut HostEntry, jobs: &[ShellJobInfo]) {
    let (list, done): (Vec<ShellJobInfo>, Vec<ShellJobInfo>) = jobs.iter().cloned().partition(running_job);
    if list.len() < e.jobs {
        e.job_ended = Some(Instant::now());
    }
    e.jobs = list.len();
    e.job_list = list;
    e.job_done = done.into_iter().rev().take(JOB_HISTORY).collect();
    e.job_seen = Some(Instant::now());
}

/// Os motores abertos, pelo número de cada um.
static POOL: Mutex<BTreeMap<u64, HostEntry>> = Mutex::new(BTreeMap::new());
/// Execuções que um motor começou sozinho, esperando o app: (pasta, sessão do Slim, execução).
static ADOPTED: Mutex<Vec<(PathBuf, String, RunHandle)>> = Mutex::new(Vec::new());
/// O que os motores têm a dizer fora de uma resposta: (pasta, sessão do Slim, aviso).
static NOTICES: Mutex<Vec<(PathBuf, String, Notice)>> = Mutex::new(Vec::new());

/// Aviso de um motor para a conversa dele, fora de uma resposta (ver `take_notices`).
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// Aviso do Slim (o MCP que não conectou, a resposta a um `/mcp`); `is_error`: algo que ele
    /// tentou sozinho falhou.
    Text { text: String, is_error: bool },
    /// A saída de um comando em segundo plano, pedida pela pessoa.
    JobOutput { id: String, command: String, text: String },
    /// Entrar num servidor MCP pela página de login; `opened`: o Slim já abriu o navegador.
    McpLogin { name: String, url: String, opened: bool },
}

/// Um comando em segundo plano rodando no motor de uma conversa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobView {
    pub id: String,
    pub command: String,
    pub state: String,
    pub elapsed_s: u64,
    /// Começado pela pessoa (`!&`), não pelo agente.
    pub user: bool,
    /// Como terminou ("concluído", "falhou · exit 2"); `None`: ainda roda.
    pub outcome: Option<String>,
}

fn running_job(j: &ShellJobInfo) -> bool {
    matches!(j.state.as_str(), "running" | "interrupting" | "cancelling")
}

/// Como um job terminou, nas palavras do `/jobs` do terminal.
fn job_outcome(j: &ShellJobInfo) -> String {
    let state = match j.state.as_str() {
        "completed" => "concluído",
        "failed" => "falhou",
        "cancelled" => "cancelado",
        "interrupted" => "interrompido",
        "lost" => "perdido",
        other => other,
    };
    match j.exit_code {
        Some(code) if code != 0 => format!("{state} · exit {code}"),
        _ => state.to_string(),
    }
}
static NEXT_HOST: AtomicU64 = AtomicU64::new(1);
/// Motores criados desde que o app abriu (os testes conferem o reaproveitamento por ele).
static ENGINES_STARTED: AtomicU64 = AtomicU64::new(0);
/// Contagem total de jobs ativos/recentes no pool: permite zero-lock no fast path de cada quadro.
static JOBS_PRESENT: AtomicUsize = AtomicUsize::new(0);
/// Evita abrir múltiplos prewarms concorrentes para a mesma `(pasta, sessão)`.
static PREWARMING: Mutex<Option<HashSet<(PathBuf, String)>>> = Mutex::new(None);
/// Último estado ao vivo dos servidores MCP por pasta de projeto (atualizado em tempo real pelos motores).
static LIVE_MCP: Mutex<Option<HashMap<PathBuf, Vec<McpServerView>>>> = Mutex::new(None);
/// Revisão monotônica das atualizações ao vivo de MCP (para a aba Configurações → MCP notar na hora).
static LIVE_MCP_REV: AtomicU64 = AtomicU64::new(0);
/// Estado em tempo real dos subagentes avulsos por `(pasta, id_da_sessao)`.
static LIVE_SUBAGENTS: Mutex<Option<HashMap<(PathBuf, String), Vec<SubagentInfo>>>> = Mutex::new(None);
/// Contagem total de subagentes presentes (fast path zero-lock quando nenhum subagente existe).
static SUBAGENTS_PRESENT: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheDriftInfo {
    pub hit_ratio_pct: u8,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cause: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextTelemetry {
    pub provider: String,
    pub model: String,
    pub system_bytes: u64,
    pub tool_schema_bytes: u64,
    pub history_bytes: u64,
    pub tool_result_bytes: u64,
    pub estimated_tokens: u64,
    pub context_window_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub last_compaction: Option<(u64, u64, u64)>,
    pub drift: Option<CacheDriftInfo>,
    pub drift_count: u64,
}

impl ContextTelemetry {
    /// Tokens efetivos ponderados por economia de KV-cache: `cache_read` pesa 0,1×,
    /// `cache_write` 1,25×, `uncached` 1× e `output` 4×.
    pub fn weighted_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_write_tokens.saturating_mul(5) / 4)
            .saturating_add(self.cache_read_tokens / 10)
            .saturating_add(self.output_tokens.saturating_mul(4))
    }

    pub fn cache_hit_pct(&self) -> Option<u8> {
        let denom = self
            .uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens);
        (denom > 0).then(|| ((u128::from(self.cache_read_tokens) * 100) / u128::from(denom)).min(100) as u8)
    }
}

enum ContextUpdate {
    Snapshot {
        provider: String,
        model: String,
        system_bytes: u64,
        tool_schema_bytes: u64,
        history_bytes: u64,
        tool_result_bytes: u64,
        estimated_tokens: u64,
        context_window_tokens: u64,
    },
    Usage {
        uncached_input_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
        output_tokens: u64,
    },
    Drift(CacheDriftInfo),
    Compacted(u64, u64, u64),
}

static LIVE_CONTEXT: Mutex<Option<HashMap<(PathBuf, String), ContextTelemetry>>> = Mutex::new(None);
/// Sessões onde `CacheDriftDetected` (`provider_eviction_or_ttl_expired`) disparou auto-proteção de TTL.
static KEEP_ALIVE_PROMOTED: Mutex<Option<HashSet<(PathBuf, String)>>> = Mutex::new(None);

fn apply_context_update(t: &mut ContextTelemetry, upd: ContextUpdate) {
    match upd {
        ContextUpdate::Snapshot { provider, model, system_bytes, tool_schema_bytes, history_bytes, tool_result_bytes, estimated_tokens, context_window_tokens } => {
            if !provider.is_empty() {
                t.provider = provider;
            }
            if !model.is_empty() {
                t.model = model;
            }
            t.system_bytes = system_bytes;
            t.tool_schema_bytes = tool_schema_bytes;
            t.history_bytes = history_bytes;
            t.tool_result_bytes = tool_result_bytes;
            t.estimated_tokens = estimated_tokens;
            t.context_window_tokens = context_window_tokens;
        }
        ContextUpdate::Usage { uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens } => {
            t.uncached_input_tokens = t.uncached_input_tokens.saturating_add(uncached_input_tokens);
            t.cache_read_tokens = t.cache_read_tokens.saturating_add(cache_read_tokens);
            t.cache_write_tokens = t.cache_write_tokens.saturating_add(cache_write_tokens);
            t.output_tokens = t.output_tokens.saturating_add(output_tokens);
        }
        ContextUpdate::Drift(info) => {
            t.drift_count = t.drift_count.saturating_add(1);
            t.drift = Some(info);
        }
        ContextUpdate::Compacted(before, after, duration_ms) => {
            t.last_compaction = Some((before, after, duration_ms));
            t.drift = None;
        }
    }
}

fn update_live_context(cwd: &Path, session: Option<&str>, updates: Vec<ContextUpdate>) {
    if updates.is_empty() {
        return;
    }
    let session_str = session.unwrap_or("");
    let key = (cwd.to_path_buf(), session_str.to_string());
    let evicted = updates.iter().any(|u| {
        matches!(u, ContextUpdate::Drift(info) if info.cause == "provider_eviction_or_ttl_expired")
    });
    if evicted && !session_str.is_empty() {
        lock(&KEEP_ALIVE_PROMOTED)
            .get_or_insert_with(HashSet::new)
            .insert(key.clone());
    }
    let mut guard = lock(&LIVE_CONTEXT);
    let map = guard.get_or_insert_with(HashMap::new);
    if !session_str.is_empty()
        && let Some(prev) = map.remove(&(cwd.to_path_buf(), String::new()))
    {
        map.entry(key.clone()).or_insert(prev);
    }
    let entry = map.entry(key).or_default();
    for upd in updates {
        apply_context_update(entry, upd);
    }
    let prefix_tokens = entry
        .cache_read_tokens
        .max(entry.cache_write_tokens)
        .max(entry.estimated_tokens);
    drop(guard);
    if !session_str.is_empty() {
        let mut pool = lock(&POOL);
        for host in pool.values_mut() {
            if host.cwd == cwd && host.session.as_deref() == Some(session_str) {
                host.cached_prefix_tokens = prefix_tokens;
                if evicted {
                    host.keep_alive_promoted = true;
                }
            }
        }
    }
    crate::agent::wake();
}

pub fn context_telemetry_snapshot(cwd: &Path, session_id: &str) -> Option<ContextTelemetry> {
    let guard = lock(&LIVE_CONTEXT);
    let map = guard.as_ref()?;
    map.get(&(cwd.to_path_buf(), session_id.to_string())).or_else(|| map.get(&(cwd.to_path_buf(), String::new()))).cloned()
}

fn record_live_subagents(cwd: &Path, session: Option<&str>, list: Vec<SubagentInfo>) {
    let session_str = session.unwrap_or("");
    let key = (cwd.to_path_buf(), session_str.to_string());
    let mut guard = lock(&LIVE_SUBAGENTS);
    let map = guard.get_or_insert_with(HashMap::new);
    if !session_str.is_empty() {
        map.remove(&(cwd.to_path_buf(), String::new()));
    }
    if list.is_empty() {
        map.remove(&key);
    } else {
        map.insert(key, list);
    }
    let total: usize = map.values().map(Vec::len).sum();
    SUBAGENTS_PRESENT.store(total, Ordering::Relaxed);
    drop(guard);
    crate::agent::wake();
}

fn clear_live_subagents(cwd: &Path, session: Option<&str>) {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return;
    }
    let mut guard = lock(&LIVE_SUBAGENTS);
    let Some(map) = guard.as_mut() else {
        return;
    };
    let mut removed = false;
    if let Some(id) = session.filter(|s| !s.is_empty()) {
        removed |= map.remove(&(cwd.to_path_buf(), id.to_string())).is_some();
    }
    removed |= map.remove(&(cwd.to_path_buf(), String::new())).is_some();
    if removed {
        let total: usize = map.values().map(Vec::len).sum();
        SUBAGENTS_PRESENT.store(total, Ordering::Relaxed);
        drop(guard);
        crate::agent::wake();
    }
}

/// Só para a foto de conferência: põe subagentes de exemplo na conversa `session` da pasta `cwd`.
pub fn demo_live_subagents(cwd: &Path, session: &str, list: Vec<SubagentInfo>) {
    record_live_subagents(cwd, Some(session), list);
}

/// Para as fotos de demonstração: um motor parado com estes comandos em segundo plano
/// (`(comando, estado, ms, código)`; "running" ainda roda).
pub fn demo_jobs(cwd: &Path, session: &str, list: &[(&str, &str, u64, Option<i32>)]) {
    let info = |(k, (cmd, state, ms, code)): (usize, &(&str, &str, u64, Option<i32>))| ShellJobInfo {
        id: format!("demo-{k}"),
        command: cmd.to_string(),
        origin: "agent".into(),
        state: state.to_string(),
        elapsed_ms: *ms,
        exit_code: *code,
        output_bytes: 0,
    };
    let (running, done): (Vec<_>, Vec<_>) = list.iter().enumerate().map(info).partition(running_job);
    let mut pool = lock(&POOL);
    let id = u64::MAX - 4000 - NEXT_HOST.fetch_add(1, Ordering::Relaxed);
    pool.insert(id, HostEntry { tx: Some(channel().0), cwd: cwd.to_path_buf(), session: Some(session.to_string()), jobs: running.len(), job_list: running, job_done: done, ..HostEntry::default() });
    recount_jobs(&pool);
}

/// Lê os subagentes avulsos da conversa sem copiar a lista (zero-lock quando não há nenhum).
fn with_live_subagents<R>(cwd: &Path, session_id: &str, read: impl FnOnce(&[SubagentInfo]) -> R) -> Option<R> {
    if SUBAGENTS_PRESENT.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let guard = lock(&LIVE_SUBAGENTS);
    let map = guard.as_ref()?;
    let list = map.get(&(cwd.to_path_buf(), session_id.to_string())).or_else(|| map.get(&(cwd.to_path_buf(), String::new())))?;
    Some(read(list))
}

/// Fotografia em tempo real dos subagentes avulsos da conversa.
pub fn subagents_snapshot(cwd: &Path, session_id: &str) -> Vec<SubagentInfo> {
    with_live_subagents(cwd, session_id, <[SubagentInfo]>::to_vec).unwrap_or_default()
}

/// Pulso dos subagentes de uma conversa: quantos trabalham, quantos esperam a pessoa e uma marca
/// que muda sempre que algum deles avança.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubagentPulse {
    /// Na fila ou rodando.
    pub live: usize,
    pub paused: usize,
    pub mark: u64,
}

impl SubagentPulse {
    /// Entra na marca tudo o que só muda quando o subagente produz algo: estado, passos, saída,
    /// texto e tokens. `elapsed_ms` fica de fora (anda sozinho, mesmo com o subagente travado).
    pub fn of(list: &[SubagentInfo]) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut pulse = Self::default();
        for s in list {
            match s.status {
                SubagentStatus::Paused => pulse.paused += 1,
                _ if s.status.is_active() => pulse.live += 1,
                _ => {}
            }
            s.id.hash(&mut h);
            std::mem::discriminant(&s.status).hash(&mut h);
            s.activity.hash(&mut h);
            s.steps.len().hash(&mut h);
            if let Some(last) = s.steps.last() {
                (last.id.as_str(), last.running, last.preview.len(), last.duration_ms).hash(&mut h);
            }
            (s.live_text.len(), s.input_tokens, s.output_tokens, s.pending_steers, s.queued_messages).hash(&mut h);
        }
        pulse.mark = h.finish();
        pulse
    }
}

/// Pulso dos subagentes avulsos da conversa (zerado quando não há nenhum).
pub fn subagents_pulse(cwd: &Path, session_id: &str) -> SubagentPulse {
    with_live_subagents(cwd, session_id, SubagentPulse::of).unwrap_or_default()
}

fn send_subagent_cmd(cwd: &Path, session_id: &str, command: UiCommand) -> bool {
    let target = {
        let pool = lock(&POOL);
        pool.values()
            .find(|e| {
                e.tx.is_some()
                    && e.cwd == cwd
                    && if session_id.is_empty() {
                        e.session.is_none()
                    } else {
                        e.session.as_deref() == Some(session_id)
                    }
            })
            .and_then(|e| Some((e.commands.clone()?, e.wake.clone())))
    };
    let Some((cmd, wake)) = target else {
        return false;
    };
    if cmd.send(command).is_ok() {
        if let Some(w) = wake {
            w.notify();
        }
        true
    } else {
        false
    }
}

pub fn subagent_pause(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(cwd, session_id, UiCommand::SubagentPause { id: id.to_string() })
}

pub fn subagent_resume(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(cwd, session_id, UiCommand::SubagentResume { id: id.to_string() })
}

pub fn subagent_message(cwd: &Path, session_id: &str, id: &str, message: String, steer: bool) -> bool {
    send_subagent_cmd(cwd, session_id, UiCommand::SubagentMessage { id: id.to_string(), message, steer })
}

pub fn subagent_cancel(cwd: &Path, session_id: &str, id: &str) -> bool {
    send_subagent_cmd(cwd, session_id, UiCommand::SubagentCancel { id: id.to_string() })
}

fn record_live_mcp(cwd: &Path, servers: &[McpServerView]) {
    let filtered: Vec<McpServerView> = servers.iter().filter(|s| s.name != "slim_swarm").cloned().collect();
    lock(&LIVE_MCP).get_or_insert_with(HashMap::new).insert(cwd.to_path_buf(), filtered);
    LIVE_MCP_REV.fetch_add(1, Ordering::Relaxed);
    // Acorda a tela já sem a trava: o `request_repaint` pega a do egui.
    crate::agent::wake();
}

/// Revisão atual dos estados de MCP vindos de motores ao vivo.
pub fn live_mcp_revision() -> u64 {
    LIVE_MCP_REV.load(Ordering::Relaxed)
}

/// Servidores MCP em execução (status e contagem de ferramentas) reportados pelo motor vivo da pasta.
pub fn live_mcp_servers(cwd: &Path) -> Vec<McpServerView> {
    let guard = lock(&LIVE_MCP);
    guard.as_ref().and_then(|m| m.get(cwd)).cloned().unwrap_or_default()
}

/// Se há ao menos um motor vivo aberto para a pasta `cwd`.
pub fn has_live_engine(cwd: &Path) -> bool {
    let pool = lock(&POOL);
    pool.values().any(|e| e.tx.is_some() && e.cwd == cwd)
}

/// Pede recarga imediata do MCP em todos os motores vivos da pasta `cwd` (ou de todas as pastas,
/// se `cwd` for `None`, como em mudanças globais). Motores que não estavam rodando jobs recebem
/// o `McpRefresh` na hora para que os agentes passem a enxergar a alteração em tempo real.
static HUB_TRUST_EPOCH: AtomicU64 = AtomicU64::new(1);

pub fn reload_live_mcp(cwd: Option<&Path>) -> usize {
    let trust_epoch = HUB_TRUST_EPOCH.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let hub_stamp = cwd
        .map(config_stamp)
        .map(config_stamp_u64)
        .unwrap_or(trust_epoch);
    let hub_reconciled = crate::project_hub::reconcile_mcp(cwd, hub_stamp);
    let targets: Vec<(Sender<UiCommand>, Option<WakeSignal>)> = {
        let mut pool = lock(&POOL);
        let mut out = Vec::new();
        for e in pool.values_mut() {
            if e.tx.is_some() && cwd.is_none_or(|c| e.cwd == c) {
                if let Some(cmd) = e.commands.clone() {
                    out.push((cmd, e.wake.clone()));
                }
                e.config = config_stamp(&e.cwd);
            }
        }
        out
    };
    if hub_reconciled > 0 {
        // O hub compartilhado já reconciliou uma única vez; acorda as threads
        // para refletir o novo revision sem disparar N reconciliações paralelas.
        for (_, wake) in targets {
            if let Some(w) = wake {
                w.notify();
            }
        }
        return hub_reconciled;
    }
    let mut sent = 0;
    for (cmd, wake) in targets {
        if cmd.send(UiCommand::McpRefresh).is_ok() {
            sent += 1;
            if let Some(w) = wake {
                w.notify();
            }
        }
    }
    sent
}

fn config_stamp_u64(stamp: ConfigStamp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    stamp.0.hash(&mut hasher);
    hasher.finish()
}

/// Envia uma ação direta de MCP (`McpReconnect`, `McpTest`, `McpLogin`, `McpLogout`…) ao motor vivo
/// da pasta `cwd`, se houver algum aberto.
pub fn live_mcp_action(cwd: &Path, command: UiCommand) -> bool {
    let target = {
        let pool = lock(&POOL);
        pool.values()
            .find(|e| e.tx.is_some() && e.cwd == cwd)
            .and_then(|e| Some((e.commands.clone()?, e.wake.clone())))
    };
    let Some((cmd, wake)) = target else {
        return false;
    };
    if cmd.send(command).is_ok() {
        if let Some(w) = wake {
            w.notify();
        }
        true
    } else {
        false
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn recount_jobs(pool: &BTreeMap<u64, HostEntry>) {
    let total: usize = pool.values().filter(|e| e.tx.is_some()).map(|e| e.jobs.saturating_add(e.job_done.len())).sum();
    JOBS_PRESENT.store(total, Ordering::Relaxed);
}

fn send_host(e: &HostEntry, msg: HostMsg) -> Result<(), SendError<HostMsg>> {
    let Some(tx) = e.tx.as_ref() else {
        return Err(SendError(msg));
    };
    tx.send(msg)?;
    if let Some(wake) = &e.wake {
        wake.notify();
    }
    Ok(())
}

/// Pede o fim de um motor (sem esperar). Quem manda depois não acha mais o motor.
fn close_entry(e: &mut HostEntry) {
    if let Some(tx) = e.tx.take() {
        let _ = tx.send(HostMsg::Shutdown);
        if let Some(wake) = &e.wake {
            wake.notify();
        }
    }
}

/// Pontuação de valor para evicção do `POOL`: o menor valor é fechado primeiro.
/// Preserva motores saudáveis, membros de Swarm ativos e sessões com KV-cache
/// quente (< 295 s e >= 10k tokens ou promovidas), desempatando por `idle_since`.
fn eviction_rank(e: &HostEntry, now: Instant) -> (u8, u8, u8, u64, Option<Instant>) {
    let healthy = u8::from(!e.stale && !e.no_login && !e.relogin);
    let is_swarm = u8::from(e.key.board.is_some());
    let kv_warm = u8::from(
        e.last_provider_activity
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(295))
            && (e.cached_prefix_tokens >= 10_000 || e.keep_alive_promoted),
    );
    let prefix_bucket = e.cached_prefix_tokens / 10_000;
    (healthy, is_swarm, kv_warm, prefix_bucket, e.idle_since)
}

/// O motor `id` ficou parado: entra na conta dos ociosos e, passado o limite dinâmico
/// (`MAX_IDLE + swarm_idle`, teto 20), fecha o motor ocioso de menor valor de cache.
fn mark_idle(id: u64, since: Instant) {
    const MAX_DYNAMIC_IDLE: usize = 20;
    let now = Instant::now();
    let mut pool = lock(&POOL);
    if let Some(e) = pool.get_mut(&id) {
        e.idle_since = Some(since);
        e.last_provider_activity = Some(since);
    }
    loop {
        let idle_total = pool.values().filter(|e| e.tx.is_some() && e.idle_since.is_some()).count();
        let swarm_idle = pool
            .values()
            .filter(|e| e.tx.is_some() && e.idle_since.is_some() && e.key.board.is_some())
            .count();
        let cap = (MAX_IDLE + swarm_idle).min(MAX_DYNAMIC_IDLE);
        if idle_total <= cap {
            break;
        }
        let victim = pool
            .values_mut()
            .filter(|e| e.tx.is_some() && closable(e) && e.idle_since.is_some())
            .min_by_key(|e| eviction_rank(e, now));
        match victim {
            Some(e) => close_entry(e),
            None => break,
        }
    }
    recount_jobs(&pool);
}

/// Guardião preditivo de TTL de KV-cache: quando a pessoa está ativa (ou com rascunho digitado),
/// o motor tem prefixo grande (>= 25k tokens) e está prestes a expirar (janela 4m..4m58s),
/// dispara `UiCommand::CacheKeepAlive` mantendo o teto de 15 minutos de ociosidade.
pub fn maybe_keep_alive(cwd: &Path, session_id: &str, user_active: bool, has_draft: bool) -> bool {
    const MIN_CACHED_PREFIX_TOKENS: u64 = 25_000;
    const RENEW_FROM: Duration = Duration::from_secs(240);
    const RENEW_BEFORE: Duration = Duration::from_secs(298);
    const MAX_IDLE_KEEP_ALIVE: Duration = Duration::from_secs(900);
    const MIN_PING_GAP: Duration = Duration::from_secs(230);

    if session_id.is_empty() || (!user_active && !has_draft) {
        return false;
    }
    let promoted = lock(&KEEP_ALIVE_PROMOTED)
        .as_ref()
        .is_some_and(|set| set.contains(&(cwd.to_path_buf(), session_id.to_string())));
    let Some(tel) = context_telemetry_snapshot(cwd, session_id) else {
        return false;
    };
    let prefix_tokens = tel.cache_read_tokens.max(tel.cache_write_tokens).max(tel.estimated_tokens);
    let min_tokens = if promoted { 12_000 } else { MIN_CACHED_PREFIX_TOKENS };
    if prefix_tokens < min_tokens {
        return false;
    }
    let now = Instant::now();
    let mut pool = lock(&POOL);
    for e in pool.values_mut() {
        if e.tx.is_none() || e.jobs > 0 || e.cwd != cwd || e.session.as_deref() != Some(session_id) {
            continue;
        }
        let Some(idle_since) = e.idle_since else { continue };
        let Some(last_prov) = e.last_provider_activity else { continue };
        if now.saturating_duration_since(idle_since) > MAX_IDLE_KEEP_ALIVE {
            continue;
        }
        let since_prov = now.saturating_duration_since(last_prov);
        if since_prov < RENEW_FROM || since_prov > RENEW_BEFORE {
            continue;
        }
        if e.last_keep_alive.is_some_and(|k| now.saturating_duration_since(k) < MIN_PING_GAP) {
            continue;
        }
        if let Some(cmds) = &e.commands
            && cmds.send(UiCommand::CacheKeepAlive).is_ok()
        {
            e.last_keep_alive = Some(now);
            e.last_provider_activity = Some(now);
            return true;
        }
    }
    false
}

fn wait_done(done: &DoneSignal, max: Duration) {
    let _ = done.wait_timeout(max);
}

/// Ao fechar o app, depois de parar as execuções: fecha todos os motores e espera por eles até
/// `deadline` (os jobs em segundo plano e os servidores MCP fecham junto). `false`: algum motor
/// não fechou a tempo.
pub fn shutdown_engines(deadline: Instant) -> bool {
    let waits: Vec<Arc<DoneSignal>> = {
        let mut pool = lock(&POOL);
        let waits = pool
            .values_mut()
            .map(|e| {
                close_entry(e);
                e.done.clone()
            })
            .collect();
        recount_jobs(&pool);
        waits
    };
    for done in &waits {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !done.wait_timeout(left) {
            crate::project_hub::shutdown_all();
            return false;
        }
    }
    crate::project_hub::shutdown_all();
    waits.iter().all(|d| d.is_done())
}

/// Comandos em segundo plano rodando em todos os motores abertos (fechar o app encerra todos).
pub fn running_jobs() -> usize {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    lock(&POOL).values().filter(|e| e.tx.is_some()).map(|e| e.jobs).sum()
}

/// Conversa apagada: fecha o motor dela, se houver (sem esperar).
pub fn close_engine(cwd: &Path, session_id: &str) {
    let mut pool = lock(&POOL);
    for e in pool.values_mut().filter(|e| e.cwd == cwd && e.session.as_deref() == Some(session_id)) {
        close_entry(e);
    }
    recount_jobs(&pool);
}

/// A pessoa conectou ou desconectou o provedor `store_key`: os motores parados dele (e os que
/// abriram sem provedor) fecham, e a próxima mensagem abre um com o login novo; os que trabalham
/// ou têm job rodando fecham quando ficarem parados. Os de outros provedores seguem como estão.
pub fn retire_idle_engines(store_key: &str) {
    retire_idle_where(|_, e| e.key.provider == store_key || e.key.provider.is_empty());
}

fn retire_idle_where(pick: impl Fn(u64, &HostEntry) -> bool) {
    let mut pool = lock(&POOL);
    for (_, e) in pool.iter_mut().filter(|(k, e)| pick(**k, e)) {
        if e.idle_since.is_some() && closable(e) {
            close_entry(e);
        } else {
            e.stale = true;
            e.relogin = true;
            // O motor parado confere de novo já (ele dorme até o próximo prazo que conhecia).
            if let Some(wake) = &e.wake {
                wake.notify();
            }
        }
    }
    recount_jobs(&pool);
}

/// Execuções que um motor começou sozinho (um job terminou com a conversa parada), para o app
/// mostrar na conversa certa. Quem ninguém pegar só deixa de ser mostrada.
pub fn take_adopted() -> Vec<(PathBuf, String, RunHandle)> {
    std::mem::take(&mut *lock(&ADOPTED))
}

/// Avisos dos motores fora de uma resposta, para o app pôr na conversa de cada um. Quem ninguém
/// pegar só deixa de ser mostrado.
pub fn take_notices() -> Vec<(PathBuf, String, Notice)> {
    std::mem::take(&mut *lock(&NOTICES))
}

fn entry_running_jobs(e: &HostEntry) -> Vec<JobView> {
    let since = e.job_seen.map_or(0, |t| t.elapsed().as_millis() as u64);
    e.job_list
        .iter()
        .filter(|j| running_job(j))
        .map(|j| JobView { id: j.id.clone(), command: j.command.clone(), state: j.state.clone(), elapsed_s: j.elapsed_ms.saturating_add(since) / 1000, user: j.origin == "user", outcome: None })
        .collect()
}

fn entry_finished_jobs(e: &HostEntry) -> Vec<JobView> {
    e.job_done
        .iter()
        .map(|j| JobView { id: j.id.clone(), command: j.command.clone(), state: j.state.clone(), elapsed_s: j.elapsed_ms / 1000, user: j.origin == "user", outcome: Some(job_outcome(j)) })
        .collect()
}

/// Fotografia única de jobs em andamento e recém-terminados (zero-lock quando nenhum motor tem job).
pub fn jobs_snapshot(cwd: &Path, session_id: &str) -> (Vec<JobView>, Vec<JobView>) {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return (Vec::new(), Vec::new());
    }
    let pool = lock(&POOL);
    let Some(e) = pool.values().find(|e| e.tx.is_some() && e.cwd == cwd && e.session.as_deref() == Some(session_id)) else { return (Vec::new(), Vec::new()) };
    (entry_running_jobs(e), entry_finished_jobs(e))
}

/// Os comandos em segundo plano rodando no motor desta conversa (o tempo conta até agora).
pub fn jobs(cwd: &Path, session_id: &str) -> Vec<JobView> {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let pool = lock(&POOL);
    let Some(e) = pool.values().find(|e| e.tx.is_some() && e.cwd == cwd && e.session.as_deref() == Some(session_id)) else { return Vec::new() };
    entry_running_jobs(e)
}

/// Os comandos em segundo plano desta conversa que já terminaram, do mais recente ao mais antigo,
/// enquanto o motor dela vive (a saída deles ainda pode ser pedida, como no `/jobs` do terminal).
pub fn finished_jobs(cwd: &Path, session_id: &str) -> Vec<JobView> {
    if JOBS_PRESENT.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let pool = lock(&POOL);
    let Some(e) = pool.values().find(|e| e.tx.is_some() && e.cwd == cwd && e.session.as_deref() == Some(session_id)) else { return Vec::new() };
    entry_finished_jobs(e)
}

/// Manda ao motor vivo da conversa algo que não é uma mensagem (um comando, o modo). `false`:
/// sem motor aberto.
fn to_live_engine(cwd: &Path, session_id: &str, msg: HostMsg) -> bool {
    let pool = lock(&POOL);
    let Some(e) = pool.values().find(|e| e.tx.is_some() && e.cwd == cwd && e.session.as_deref() == Some(session_id)) else { return false };
    send_host(e, msg).is_ok()
}

/// "Ver saída" de um comando em segundo plano (o fim dele, como o `/jobs` do terminal).
pub fn job_output(cwd: &Path, session_id: &str, job: &str) -> bool {
    to_live_engine(cwd, session_id, HostMsg::Command { base: None, command: UiCommand::JobOutput { id: job.into(), offset: None, before: None }, mode: None })
}

/// "Interromper" (Ctrl-C, `interrupt`) ou "Parar" um comando em segundo plano. `mode`: o da
/// conversa; o motor parado passa para ele antes (o Slim só aceita no automático e avisa se recusar).
pub fn job_control(cwd: &Path, session_id: &str, job: &str, interrupt: bool, mode: OperatingMode) -> bool {
    to_live_engine(cwd, session_id, HostMsg::Command { base: None, command: UiCommand::JobControl { id: job.into(), interrupt }, mode: Some(mode) })
}

/// `/compact` com a execução em curso: o motor vivo resume na próxima pausa segura dela (como o
/// terminal); a resposta do Slim chega na execução. `false`: sem motor aberto.
pub fn compact_live(cwd: &Path, session_id: &str, instructions: String) -> bool {
    to_live_engine(cwd, session_id, HostMsg::Command { base: None, command: UiCommand::Compact { instructions }, mode: None })
}

/// A conversa trocou de modo: o motor parado dela troca já (o despertar de um job roda nele).
/// `false`: sem motor aberto (a próxima mensagem abre um no modo dela).
pub fn set_mode(cwd: &Path, session_id: &str, mode: OperatingMode) -> bool {
    to_live_engine(cwd, session_id, HostMsg::Mode(mode))
}

/// `!& comando`: um comando da pessoa em segundo plano no motor da conversa, no modo dela; sem
/// motor aberto, abre um que retoma a sessão. A resposta do Slim chega como aviso.
pub fn background_shell(base: RunRequest, command: String) {
    let mode = Some(mode_of(&base));
    route(move || open(base.clone(), HostMsg::Command { base: Some(base), command: UiCommand::RunBackgroundShell { command }, mode }));
}

/// Separa as palavras de um comando como o terminal: aspas simples ou duplas juntam espaços.
fn command_words(input: &str) -> Result<Vec<String>, &'static str> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => current.push(inner),
                        None => return Err("aspas não fechadas"),
                    }
                }
            }
            '"' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if chars.peek() == Some(&'"') => {
                            chars.next();
                            current.push('"');
                        }
                        Some(inner) => current.push(inner),
                        None => return Err("aspas não fechadas"),
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_token {
                    words.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        words.push(current);
    }
    Ok(words)
}

/// O comando do Slim para um `/mcp …` digitado (a mesma gramática do terminal, com aspas).
/// `Err`: o jeito de usar.
pub fn mcp_command(text: &str) -> Result<UiCommand, String> {
    const USAGE: &str = "Use /mcp, /mcp add NOME COMANDO [ARGUMENTOS…] [--global], /mcp add NOME --url URL [--global], /mcp remove NOME, /mcp reconnect NOME, /mcp disconnect NOME, /mcp enable NOME, /mcp disable NOME, /mcp login NOME [URL-DE-REDIRECIONAMENTO], /mcp logout NOME, /mcp trust, /mcp untrust ou /mcp reload.";
    let words = command_words(text).map_err(|e| format!("/mcp: {e}"))?;
    let mut words = words.into_iter();
    if words.next().as_deref() != Some("/mcp") {
        return Err(USAGE.into());
    }
    let verb = words.next();
    let rest: Vec<String> = words.collect();
    // Os que levam um nome e nada mais.
    let named = |f: fn(String) -> UiCommand| match rest.as_slice() {
        [name] => Ok(f(name.clone())),
        _ => Err(USAGE.to_string()),
    };
    match verb.as_deref() {
        None | Some("list") if rest.is_empty() => Ok(UiCommand::McpRefresh),
        Some("reload") if rest.is_empty() => Ok(UiCommand::McpRefresh),
        Some(verb @ ("trust" | "untrust")) if rest.len() <= 1 => Ok(UiCommand::McpTrust { trust: verb == "trust", name: rest.first().cloned() }),
        Some("login") => match rest.as_slice() {
            [name] => Ok(UiCommand::McpLogin { name: name.clone(), redirect_url: None }),
            [name, url] => Ok(UiCommand::McpLogin { name: name.clone(), redirect_url: Some(url.clone()) }),
            _ => Err(USAGE.into()),
        },
        Some("logout") => named(|name| UiCommand::McpLogout { name }),
        Some("reconnect") => named(|name| UiCommand::McpReconnect { name }),
        Some("disconnect") => named(|name| UiCommand::McpDisconnect { name }),
        Some("remove" | "rm") => named(|name| UiCommand::McpRemove { name }),
        Some("enable") => named(|name| UiCommand::McpEnable { name, enabled: true }),
        Some("disable") => named(|name| UiCommand::McpEnable { name, enabled: false }),
        Some("add") => {
            let Some((name, rest)) = rest.split_first() else { return Err(USAGE.into()) };
            let global = rest.iter().any(|w| w == "--global");
            let rest: Vec<&String> = rest.iter().filter(|w| *w != "--global").collect();
            let (command, url, args) = match rest.as_slice() {
                [flag, url] if flag.as_str() == "--url" => (None, Some((*url).clone()), Vec::new()),
                [command, args @ ..] if !command.is_empty() && !command.starts_with('-') => (Some((*command).clone()), None, args.iter().map(|a| (*a).clone()).collect()),
                _ => return Err(USAGE.into()),
            };
            // O mesmo nome que o terminal aceita.
            let valid = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !valid {
                return Err("Nome de servidor inválido (use letras, dígitos, _ e -, até 64).".into());
            }
            Ok(UiCommand::McpAdd { name: name.clone(), command, args, url, global })
        }
        _ => Err(USAGE.into()),
    }
}

/// `/mcp …` no motor da conversa (as mudanças só com ele parado; o Slim recusa durante uma
/// resposta); sem motor aberto, abre um que retoma a sessão. A resposta chega como aviso.
pub fn mcp(base: RunRequest, text: &str) -> Result<(), String> {
    let command = mcp_command(text)?;
    route(move || open(base.clone(), HostMsg::Command { base: Some(base), command, mode: None }));
    Ok(())
}

/// `/compact [instruções]` no motor da conversa; sem motor aberto, abre um que retoma a sessão.
pub fn compact(base: RunRequest, instructions: String) -> RunHandle {
    let (handle, sub) = pair();
    route(move || open(base.clone(), HostMsg::Compact { base, instructions, sub }));
    handle
}

/// `!comando` da pessoa no motor da conversa (só no automático, como no terminal): roda no
/// shell do projeto e a saída vai para o agente com a mensagem seguinte.
pub fn user_shell(base: RunRequest, command: String) -> RunHandle {
    let (handle, sub) = pair();
    route(move || open(base.clone(), HostMsg::Shell { base, command, sub }));
    handle
}

/// Roda fora da thread da interface tudo o que pode demorar (ler config, login, sessão).
fn route(f: impl FnOnce() + Send + 'static) {
    if std::thread::Builder::new().name("slim-desktop-motor".into()).spawn(f).is_err() {
        // A closure caiu sem rodar: a execução já recebeu o erro e o fim.
        crate::agent::wake();
    }
}

/// Nome que o Slim aceita como "/nome" (a mesma regra do terminal): letras, números, "-", "_" e
/// ".", e que não seja um comando do próprio Slim.
fn slash_skill_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && !slim_tui::reducer::is_native_slash_command(name)
}

/// Skills que o Slim acha para o projeto (as dele, as do `.claude`, `.agents`, `.codex` e as da
/// pasta pessoal) e roda com "/nome tarefa": (nome, primeira linha da descrição). Lê o disco.
pub fn workspace_skills(root: &Path) -> Vec<(String, String)> {
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok(found) = slim_core::skills::discover_workspace(root) else { return Vec::new() };
    found
        .active_entries()
        .iter()
        .filter(|e| slash_skill_name(&e.name))
        .map(|e| {
            let about = e.metadata.description.lines().next().unwrap_or("").trim();
            (e.name.clone(), about.chars().take(160).collect())
        })
        .collect()
}

/// Quem recebe os eventos de uma mensagem. Ao cair, garante o fim (`Exited`) e marca a execução
/// como acabada, aconteça o que acontecer no caminho.
struct Sub {
    tx: Sender<AgentEvent>,
    ctl: Receiver<Ctl>,
    done: Arc<DoneSignal>,
    wake: Arc<Mutex<Option<WakeSignal>>>,
    /// Execução que o motor começou sozinho: se o app não a quiser, só deixa de encaminhar.
    adopted: bool,
    finished: bool,
}

impl Sub {
    fn attach_wake(&self, wake: &WakeSignal) {
        *lock(&self.wake) = Some(wake.clone());
        wake.notify();
    }

    fn say(&self, ev: AgentEvent) -> bool {
        self.tx.send(ev).is_ok()
    }

    fn finish(mut self, code: Option<i32>) {
        let _ = self.tx.send(AgentEvent::Exited { code, stderr_tail: String::new() });
        self.finished = true;
        crate::agent::wake();
    }
}

impl Drop for Sub {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.tx.send(AgentEvent::Error("O motor do Slim parou sem concluir a resposta.".into()));
            let _ = self.tx.send(AgentEvent::Exited { code: Some(0), stderr_tail: String::new() });
            crate::agent::wake();
        }
        self.done.mark_done();
    }
}

fn pair() -> (RunHandle, Sub) {
    let (tx, rx) = channel();
    let (ctl_tx, ctl_rx) = channel();
    let done = DoneSignal::new();
    let wake = Arc::new(Mutex::new(None));
    (RunHandle::new(rx, Control { tx: Some(ctl_tx), done: done.clone(), wake: wake.clone() }), Sub { tx, ctl: ctl_rx, done, wake, adopted: false, finished: false })
}

/// Para os testes da tela: um motor aberto (sem Slim) com `jobs` comandos em segundo plano
/// rodando, até a guarda cair.
#[cfg(test)]
pub(crate) struct FakeJobs(u64);

#[cfg(test)]
impl FakeJobs {
    pub(crate) fn new(jobs: usize) -> Self {
        let id = u64::MAX - 2000 - NEXT_HOST.fetch_add(1, Ordering::Relaxed);
        let mut pool = lock(&POOL);
        pool.insert(id, HostEntry { tx: Some(channel().0), cwd: PathBuf::from("/teste-jobs-falsos"), jobs, ..HostEntry::default() });
        recount_jobs(&pool);
        FakeJobs(id)
    }
}

#[cfg(test)]
impl Drop for FakeJobs {
    fn drop(&mut self) {
        let mut pool = lock(&POOL);
        pool.remove(&self.0);
        recount_jobs(&pool);
    }
}

/// Para os testes da tela: uma execução cujos eventos o próprio teste manda.
#[cfg(test)]
pub(crate) fn scripted_run() -> (RunHandle, Sender<AgentEvent>) {
    let (tx, rx) = channel();
    let (ctl, _) = channel();
    (RunHandle::new(rx, Control { tx: Some(ctl), done: DoneSignal::new(), wake: Arc::new(Mutex::new(None)) }), tx)
}

/// Para os testes da tela: como `scripted_run`, guardando as mensagens em trânsito que a tela
/// mandou para a execução.
#[cfg(test)]
pub(crate) fn scripted_run_with_steers() -> (RunHandle, Sender<AgentEvent>, impl Fn() -> Vec<String>) {
    let (tx, rx) = channel();
    let (ctl, ctl_rx) = channel();
    let steers = move || ctl_rx.try_iter().filter_map(|c| if let Ctl::Steer(t) = c { Some(t) } else { None }).collect();
    (RunHandle::new(rx, Control { tx: Some(ctl), done: DoneSignal::new(), wake: Arc::new(Mutex::new(None)) }), tx, steers)
}

fn prewarm_endpoint_for(provider: &str) -> Option<&'static str> {
    use slim_core::provider::*;
    match provider {
        "anthropic" => Some("https://api.anthropic.com"),
        "openai" | "openai-compatible" => Some("https://api.openai.com"),
        "openai-codex" => Some(CODEX_BACKEND_ENDPOINT),
        "opencode-go" => Some(OPENCODE_GO_BASE_URL),
        "opencode-zen" => Some(OPENCODE_ZEN_BASE_URL),
        "clinepass" => Some(CLINEPASS_BASE_URL),
        "command-code" => Some(COMMANDCODE_BASE_URL),
        "xai" => Some(XAI_BASE_URL),
        "open-design" => Some(OPEN_DESIGN_BASE_URL),
        "devin" => Some(DEVIN_DEFAULT_BASE_URL),
        _ => None,
    }
}

struct PrewarmGuard(PathBuf, String);
impl Drop for PrewarmGuard {
    fn drop(&mut self) {
        if let Some(set) = lock(&PREWARMING).as_mut() {
            set.remove(&(self.0.clone(), self.1.clone()));
        }
    }
}

/// Pré-aquece conexão HTTP com o provedor e, quando a conversa já tem sessão do Slim, retoma o
/// motor em segundo plano para eliminar latência fria ao enviar a próxima mensagem.
pub fn prewarm(req: RunRequest) {
    if req.kind != AgentKind::Slim {
        return;
    }
    let endpoint = prewarm_endpoint_for(req.provider.trim());
    let resume_key = req.resume.as_ref().and_then(|id| {
        session_path(&req.cwd, id).is_some_and(|p| p.is_file()).then(|| (req.cwd.clone(), id.clone()))
    });
    if let Some((cwd, id)) = resume_key {
        let already_warm = lock(&POOL).values().any(|e| e.tx.is_some() && e.cwd == cwd && e.session.as_deref() == Some(id.as_str()));
        if already_warm {
            if let Some(ep) = endpoint {
                route(move || slim_cli::prewarm_provider_endpoint(ep));
            }
            return;
        }
        let inserted = {
            let mut guard = lock(&PREWARMING);
            guard.get_or_insert_with(HashSet::new).insert((cwd.clone(), id.clone()))
        };
        if !inserted {
            return;
        }
        route(move || {
            let _guard = PrewarmGuard(cwd, id);
            if let Some(ep) = endpoint {
                slim_cli::prewarm_provider_endpoint(ep);
            }
            open(req, HostMsg::Prewarm);
        });
    } else if let Some(ep) = endpoint {
        route(move || slim_cli::prewarm_provider_endpoint(ep));
    }
}

fn live_effort_for(provider: &str, model: &str, effort: &str) -> Option<ReasoningEffort> {
    use slim_core::provider as sp;
    let trimmed = effort.trim();
    if !trimmed.is_empty() {
        let eff = ReasoningEffort::parse(trimmed)?;
        let supported = match provider {
            "anthropic" => matches!(eff, ReasoningEffort::Low | ReasoningEffort::Medium | ReasoningEffort::High | ReasoningEffort::Max),
            "openai-codex" => sp::codex_model(model).map_or(true, |m| m.reasoning_levels.contains(&eff.id())),
            "opencode-go" => sp::resolve_open_code_model(model).is_some_and(|m| m.reasoning_levels.is_empty() || m.reasoning_levels.iter().any(|l| l == eff.id())),
            "opencode-zen" => sp::zen_model(model).is_some_and(|m| m.reasoning_levels.is_empty() || m.reasoning_levels.contains(&eff.id())),
            "clinepass" => {
                let levels = sp::gateway_reasoning_levels(sp::ProviderKind::ClinePass, model);
                levels.is_empty() || levels.contains(&eff.id())
            }
            "command-code" => {
                let levels = sp::gateway_reasoning_levels(sp::ProviderKind::CommandCode, model);
                levels.is_empty() || levels.contains(&eff.id())
            }
            "xai" => {
                let levels = sp::gateway_reasoning_levels(sp::ProviderKind::Xai, model);
                levels.is_empty() || levels.contains(&eff.id())
            }
            "open-design" => {
                let levels = sp::gateway_reasoning_levels(sp::ProviderKind::OpenDesign, model);
                levels.is_empty() || levels.contains(&eff.id())
            }
            "devin" => {
                let levels = sp::gateway_reasoning_levels(sp::ProviderKind::Devin, model);
                levels.is_empty() || levels.contains(&eff.id())
            }
            _ => false,
        };
        return supported.then_some(eff);
    }
    let pick = |levels: &[&str]| -> Option<ReasoningEffort> {
        if levels.is_empty() || levels.contains(&"high") {
            Some(ReasoningEffort::High)
        } else {
            levels.iter().find_map(|l| ReasoningEffort::parse(l))
        }
    };
    match provider {
        "anthropic" => Some(ReasoningEffort::High),
        "openai-codex" => sp::codex_model(model).map_or(Some(ReasoningEffort::High), |m| pick(m.reasoning_levels)),
        "opencode-go" => sp::resolve_open_code_model(model).and_then(|m| {
            let levels: Vec<&str> = m.reasoning_levels.iter().map(String::as_str).collect();
            pick(&levels)
        }),
        "opencode-zen" => sp::zen_model(model).and_then(|m| pick(m.reasoning_levels)),
        "clinepass" => pick(sp::gateway_reasoning_levels(sp::ProviderKind::ClinePass, model)),
        "command-code" => pick(sp::gateway_reasoning_levels(sp::ProviderKind::CommandCode, model)),
        "xai" => pick(sp::gateway_reasoning_levels(sp::ProviderKind::Xai, model)),
        "open-design" => pick(sp::gateway_reasoning_levels(sp::ProviderKind::OpenDesign, model)),
        "devin" => pick(sp::gateway_reasoning_levels(sp::ProviderKind::Devin, model)),
        _ => None,
    }
}

/// Comando para trocar provedor/modelo/esforço no motor vivo sem reiniciar MCP, LSP, jobs nem
/// perder o prefixo em cache (`messages[0]`, `channel_anchors` e histórico vivo).
fn live_model_command(provider: &str, model: &str, effort: &str) -> Option<UiCommand> {
    use slim_core::provider as sp;
    let provider = provider.trim();
    if provider.is_empty() {
        return None;
    }
    let resolved_default = match provider {
        "anthropic" | "openai-codex" => Some(""),
        "opencode-go" => Some(sp::OPENCODE_GO_DEFAULT_MODEL),
        "opencode-zen" => Some(sp::OPENCODE_ZEN_DEFAULT_MODEL),
        "clinepass" => Some(sp::CLINEPASS_DEFAULT_MODEL),
        "command-code" => Some(sp::COMMANDCODE_DEFAULT_MODEL),
        "xai" => Some(sp::XAI_DEFAULT_MODEL),
        "open-design" => Some(sp::OPEN_DESIGN_DEFAULT_MODEL),
        "devin" => Some(sp::DEVIN_DEFAULT_MODEL),
        _ => None,
    };
    let model = match model.trim() {
        "" => resolved_default?,
        explicit => explicit,
    };
    let valid_model = match provider {
        "anthropic" => true,
        "openai-codex" => true,
        "opencode-go" => sp::resolve_open_code_model(model).is_some(),
        "opencode-zen" => sp::zen_model(model).is_some(),
        "clinepass" => sp::is_clinepass_model_id(model),
        "command-code" => sp::is_command_code_model_id(model),
        "xai" => sp::is_xai_model_id(model),
        "open-design" => sp::is_open_design_model_id(model),
        "devin" => sp::is_devin_model_id(model),
        _ => return None,
    };
    if !valid_model {
        return None;
    }
    let eff = live_effort_for(provider, model, effort)?;
    let model = model.to_string();
    Some(match provider {
        "anthropic" => UiCommand::SetAnthropicModel { model, effort: eff },
        "openai-codex" => UiCommand::SetModel { model, effort: eff, fast: false },
        "opencode-go" => UiCommand::SetOpenCodeModel { model, effort: eff },
        "opencode-zen" => UiCommand::SetZenModel { model, effort: eff },
        "clinepass" => UiCommand::SetClinePassModel { model, effort: eff },
        "command-code" => UiCommand::SetCommandCodeModel { model, effort: eff },
        "xai" => UiCommand::SetXaiModel { model, effort: eff },
        "open-design" => UiCommand::SetOpenDesignModel { model, effort: eff },
        "devin" => UiCommand::SetDevinModel { model, effort: eff },
        _ => return None,
    })
}

fn can_live_switch_model(e: &HostEntry, key: &EngineKey, config: ConfigStamp) -> bool {
    let target_changed =
        e.key.provider != key.provider || e.key.model != key.model || e.key.effort != key.effort;
    let thinking_changed = e.key.thinking != key.thinking;
    e.key.board == key.board
        && (target_changed || thinking_changed)
        && !e.no_login
        && !keeps_old_key(e)
        && (e.config == config || e.jobs > 0 || e.shell_notes)
        && (!target_changed || live_model_command(&key.provider, &key.model, &key.effort).is_some())
}

pub fn spawn(req: RunRequest) -> RunHandle {
    let (handle, sub) = pair();
    route(move || {
        let mut sub = sub;
        if req.kind == AgentKind::Mock {
            mock(&req, &sub.tx);
            sub.finished = true;
        } else if let Err(e) = check_images(&req.cwd, &prompt_text(&req)) {
            sub.say(AgentEvent::Error(e));
            sub.finish(Some(0));
        } else {
            open(req.clone(), HostMsg::Prompt { req, sub });
        }
    });
    handle
}

/// O que vai para o motor da conversa: para o vivo dela, ou abre um. Uma mensagem com provedor ou
/// quadro diferentes (ou modelo sem troca ao vivo, ou `slim.toml` mudado sem job rodando) fecha o
/// motor antigo antes, e o novo abre o mesmo arquivo de sessão; `/compact`, `!` e os comandos vão
/// para o motor vivo como ele estiver. Nunca ficam dois motores vivos na mesma sessão.
fn open(mut base: RunRequest, mut msg: HostMsg) {
    let key = EngineKey::of(&base);
    let config = config_stamp(&base.cwd);
    let prompt = matches!(msg, HostMsg::Prompt { .. });
    let prewarm = matches!(msg, HostMsg::Prewarm);
    // Um comando sem execução não tira o motor da conta dos parados.
    let runs = !matches!(msg, HostMsg::Command { .. } | HostMsg::Mode(_) | HostMsg::Prewarm);
    let Some(id) = base.resume.clone() else {
        if prewarm {
            return;
        }
        if prompt {
            return host(base, msg, key, config, None);
        }
        return msg.refuse("Esta conversa ainda não tem uma sessão do Slim: mande uma mensagem antes.");
    };
    let waits: Vec<Arc<DoneSignal>> = {
        let mut pool = lock(&POOL);
        let mine = |e: &HostEntry| e.cwd == base.cwd && e.session.as_deref() == Some(id.as_str());
        // O motor vivo da conversa vem antes de um que ainda está fechando.
        if let Some(e) = pool.values_mut().find(|e| e.tx.is_some() && mine(e)) {
            if prewarm {
                return;
            }
            let changed = e.config != config;
            let live_model = prompt && !serves_prompt(e, &key, config) && can_live_switch_model(e, &key, config);
            if !prompt || serves_prompt(e, &key, config) || live_model {
                if live_model {
                    e.key.provider = key.provider.clone();
                    e.key.model = key.model.clone();
                    e.key.effort = key.effort.clone();
                    e.key.thinking = key.thinking;
                }
                if prompt && changed && e.refreshed != Some(config) {
                    // O motor fica: o MCP relê a configuração já; o resto, quando ele reabrir.
                    e.refreshed = Some(config);
                    if let Some(c) = &e.commands {
                        let _ = c.send(UiCommand::McpRefresh);
                    }
                    if let Some(sub) = msg.sub() {
                        sub.say(AgentEvent::Raw(if e.jobs > 0 {
                            "O slim.toml mudou: o MCP desta conversa foi recarregado; o resto da configuração vale quando os comandos em segundo plano terminarem.".into()
                        } else {
                            "O slim.toml mudou: o MCP desta conversa foi recarregado; o resto da configuração vale a partir da próxima mensagem.".into()
                        }));
                    }
                }
                match send_host(e, msg) {
                    Ok(()) => {
                        if runs {
                            e.idle_since = None;
                        }
                        return;
                    }
                    // O motor já tinha saído: a mensagem volta e abre outro.
                    Err(SendError(m)) => msg = m,
                }
            } else if let Some(sub) = msg.sub() {
                // Os jobs e a saída do `!` são do motor: somem com ele (no terminal o /model troca
                // no motor vivo).
                let why = if e.key != key {
                    "A troca de modelo, esforço ou provedor reabriu o Slim desta conversa"
                } else if e.no_login {
                    "O Slim desta conversa reabriu para usar o login do provedor"
                } else {
                    "A chave de API do provedor mudou e o Slim desta conversa reabriu com a nova"
                };
                let n = e.jobs;
                if n > 0 {
                    sub.say(AgentEvent::Raw(if n == 1 {
                        format!("{why}: o comando em segundo plano que rodava foi encerrado.")
                    } else {
                        format!("{why}: os {n} comandos em segundo plano que rodavam foram encerrados.")
                    }));
                }
                if e.shell_notes {
                    sub.say(AgentEvent::Raw(format!("{why}: a saída do último !comando não vai junto desta mensagem.")));
                }
            }
            close_entry(e);
            recount_jobs(&pool);
        }
        pool.values().filter(|e| mine(e)).map(|e| e.done.clone()).collect()
    };
    let until = Instant::now() + HANDOFF_WAIT;
    for done in &waits {
        wait_done(done, until.saturating_duration_since(Instant::now()));
    }
    if waits.iter().any(|d| !d.is_done()) {
        return msg.refuse("O motor anterior desta conversa ainda está fechando; mande de novo daqui a pouco.");
    }
    // Uma mudança de modo sem motor vale na próxima mensagem, que abre um no modo dela.
    if matches!(msg, HostMsg::Mode(_)) {
        return;
    }
    // `/compact`, `!`, prewarm e os comandos sem motor: o novo abre sem mensagem e retoma a sessão
    // pelo `ResumeSession` (assim o histórico já está carregado).
    let cold = if prompt { None } else { base.resume.take() };
    host(base, msg, key, config, cold);
}

/// Abre um motor para o que chegou primeiro e passa a ser o dono dele até ele fechar. `cold`: a
/// sessão a retomar antes (o motor abriu sem mensagem).
fn host(req: RunRequest, first: HostMsg, key: EngineKey, config: ConfigStamp, cold: Option<String>) {
    let id = NEXT_HOST.fetch_add(1, Ordering::Relaxed);
    let done = DoneSignal::new();
    let (tx, msgs) = channel();
    let session = cold.clone().or_else(|| req.resume.clone());
    let provider = key.provider.clone();
    let model = key.model.clone();
    let effort = key.effort.clone();
    let thinking = key.thinking;
    lock(&POOL).insert(id, HostEntry { tx: Some(tx), key, cwd: req.cwd.clone(), session: session.clone(), config, done: done.clone(), ..HostEntry::default() });
    match start_engine(&req) {
        Ok(engine) => {
            let commands = engine.channels.commands.clone();
            let wake = engine.channels.wake.clone();
            if let Some(e) = lock(&POOL).get_mut(&id) {
                e.commands = Some(commands);
                e.wake = Some(wake);
            }
            let mut h = Host { id, engine, msgs, done, cwd: req.cwd.clone(), session, provider, model, effort, thinking, modes: Modes::new(mode_of(&req)), attached: Vec::new(), next_prompt: 0, next_shell: 0, pending: VecDeque::new(), jobs: 0, memory: Memory::default(), mcp_asked: false };
            h.serve(first, cold);
            h.close();
        }
        Err(e) => {
            // O Slim recusa retomar uma sessão com o fim cortado ou com trabalho por decidir: a
            // conversa oferece a recuperação (o `--recover` do terminal).
            if let Some(kind) = recovery_needed(&e)
                && let Some(sub) = first.sub()
            {
                sub.say(AgentEvent::NeedsRecovery(kind));
            }
            first.refuse(&e);
            retire(id, &msgs, done, None, VecDeque::new());
        }
    }
}

/// O que uma sessão que o Slim não retoma precisa (ver `recover_session`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// O fim do arquivo ficou cortado (o app ou o Slim fecharam no meio de uma gravação).
    Repair,
    /// Há trabalho que não terminou (uma ferramenta ou um pedido ao provedor em andamento): só
    /// continua abandonando esse trabalho, sem repetir o que ele fez.
    AbandonPending,
}

/// Reconhece as recusas do Slim ao retomar uma sessão que precisa do `--recover`.
pub fn recovery_needed(message: &str) -> Option<Recovery> {
    if message.contains("explicit decision for existing pending, claimed, or suspended durable work") {
        Some(Recovery::AbandonPending)
    } else if message.contains("resume requires explicit recovery") {
        Some(Recovery::Repair)
    } else {
        None
    }
}

/// O que um evento do motor diz da retomada da sessão `id` pelo `ResumeSession` (`restored`: o
/// Slim já confirmou a sessão).
#[derive(Debug, PartialEq)]
enum Resume {
    /// A sessão foi retomada.
    Restored,
    /// O aviso que fecha a retomada.
    Closed,
    /// O Slim recusou (ou caiu): o motivo.
    Refused(String),
    /// Um aviso para a conversa (os da abertura do motor).
    Held(String),
    /// O resto, tratado como num motor parado.
    Other(UiEvent),
}

fn resume_event(ev: UiEvent, id: &str, restored: bool) -> Resume {
    match ev {
        UiEvent::SessionRestored { session_id, .. } if session_id.0.as_ref() == id => Resume::Restored,
        UiEvent::Notification { message } if message == RESUMED => Resume::Closed,
        UiEvent::Notification { message } if message.starts_with(JOB_WAKE) => Resume::Other(UiEvent::Notification { message }),
        UiEvent::Notification { message } if !restored && resume_refused(&message) => Resume::Refused(message),
        UiEvent::Notification { message } => Resume::Held(message),
        UiEvent::FatalError { message, .. } => Resume::Refused(message),
        UiEvent::RunFailed { run_id: None, message } if !restored => Resume::Refused(message),
        UiEvent::RunFailed { run_id: None, message } => Resume::Held(message),
        // Outra sessão no lugar desta (não deveria acontecer): é recusa, nunca a sessão nova.
        UiEvent::SessionSnapshot { .. } | UiEvent::SessionRestored { .. } if !restored => Resume::Refused(SESSION_FORKED.into()),
        other => Resume::Other(other),
    }
}

/// Recusa do Slim a um `ResumeSession` (inclusive as que pedem a recuperação).
fn resume_refused(message: &str) -> bool {
    RESUME_REFUSALS.iter().any(|r| message.starts_with(r)) || recovery_needed(message).is_some()
}

/// Aviso que o Slim manda sozinho a qualquer momento depois de abrir (o do MCP, quando as
/// conexões assentam): não responde ao que o app mandou.
fn opening_notice(message: &str) -> bool {
    message.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("mcp"))
}

/// O `--recover` do Slim na sessão da conversa (`abandon`: também o `--abandon-pending`, que
/// encerra o trabalho pendente sem repetir; o que ele já fez fica sem verificação). Lê e grava o
/// arquivo da sessão: rode fora da thread da interface.
pub fn recover_session(cwd: &Path, session_id: &str, abandon: bool) -> Result<(), String> {
    let path = session_path(cwd, session_id).ok_or_else(|| format!("id de sessão do Slim inválido: {session_id}"))?;
    let mut args = vec!["--headless".to_string(), "--recover".into(), path.to_string_lossy().into_owned()];
    if abandon {
        args.push("--abandon-pending".into());
    }
    let out = slim_cli::run_cli(args, "");
    if out.code == slim_cli::ExitCode::Success {
        Ok(())
    } else {
        let why = out.stderr.trim();
        Err(if why.is_empty() { out.stdout.trim().to_string() } else { why.to_string() })
    }
}

static LAST_UNDO_CHECKPOINT: Mutex<Option<(PathBuf, slim_core::checkpoint::TurnCheckpoint)>> = Mutex::new(None);

fn same_workspace_root(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    matches!(
        (std::fs::canonicalize(a), std::fs::canonicalize(b)),
        (Ok(ca), Ok(cb)) if ca == cb
    )
}

/// Turnos já finalizados desta sessão do Slim, em ordem cronológica, com
/// informação sobre o checkpoint de disco de cada um.
pub fn session_turns(cwd: &Path, session_id: &str) -> Vec<slim_core::session::TurnInfo> {
    let Some(path) = session_path(cwd, session_id) else {
        return Vec::new();
    };
    slim_core::session::list_turns(&path)
        .unwrap_or_default()
        .into_iter()
        .filter(|turn| turn.terminal)
        .collect()
}

pub fn preview_turn_restore(
    cwd: &Path,
    cp: &slim_core::checkpoint::TurnCheckpoint,
) -> Result<slim_core::checkpoint::RestoreSummary, String> {
    slim_core::checkpoint::preview_restore(cwd, cp)
}

/// Cria uma bifurcação da sessão imediatamente antes do turno `first_seq`,
/// restaura o workspace se `restore_files` estiver ativo e houver checkpoint,
/// guarda o snapshot anterior para desfazer e devolve `(novo_session_id, prompt, summary)`.
pub fn rewind_turn(
    cwd: &Path,
    session_id: &str,
    first_seq: u64,
    restore_files: bool,
) -> Result<(String, String, Option<slim_core::checkpoint::RestoreSummary>), String> {
    let path = session_path(cwd, session_id)
        .ok_or_else(|| format!("id de sessão do Slim inválido: {session_id}"))?;
    let turns = slim_core::session::list_turns(&path)
        .map_err(|e| format!("Não foi possível ler os turnos da sessão: {e}"))?;
    let turn = turns
        .iter()
        .find(|t| t.first_seq == first_seq)
        .ok_or_else(|| "Turno não encontrado no histórico desta sessão.".to_string())?;
    if !turn.terminal {
        return Err("Este turno ainda não foi finalizado.".to_string());
    }
    let draft = slim_core::session::preflight_session(&path)
        .ok()
        .and_then(|preflight| {
            preflight.records.into_iter().find_map(|rec| match rec {
                slim_core::session::DurableRecord::Entry { seq, entry } if seq == first_seq => {
                    Some(entry.content)
                }
                _ => None,
            })
        })
        .unwrap_or_else(|| turn.prompt.clone());

    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut forked_id: Option<String> = None;
    let mut forked_path: Option<PathBuf> = None;
    for attempt in 0..16u32 {
        let candidate = if attempt == 0 {
            format!("tui-rewind-{stamp}")
        } else {
            format!("tui-rewind-{stamp}-{attempt}")
        };
        match slim_core::session::fork_session_before_turn(&path, turn.index, &candidate) {
            Ok(child) => {
                forked_id = Some(candidate);
                forked_path = Some(child);
                break;
            }
            Err(slim_core::session::TurnError::Io(err))
                if err.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                continue;
            }
            Err(err) => return Err(format!("Falha ao voltar sessão: {err}")),
        }
    }
    let child_id = forked_id.ok_or_else(|| "Não foi possível gerar novo ID de sessão.".to_string())?;
    let child_path = forked_path.expect("forked path present");

    let summary = if restore_files {
        if let Some(cp) = turn.checkpoint.as_ref() {
            match slim_core::checkpoint::restore_turn_checkpoint(cwd, &child_id, cp) {
                Ok(summary) => {
                    if let Some(undo_cp) = summary.undo_checkpoint.clone() {
                        *lock(&LAST_UNDO_CHECKPOINT) = Some((cwd.to_path_buf(), undo_cp));
                    }
                    slim_core::checkpoint::prune_old_checkpoints(cwd, 40, 14);
                    Some(summary)
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&child_path);
                    return Err(format!("Falha ao restaurar arquivos: {err}"));
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    close_engine(cwd, session_id);
    Ok((child_id, draft, summary))
}

pub fn has_undo_rewind(cwd: &Path) -> bool {
    lock(&LAST_UNDO_CHECKPOINT)
        .as_ref()
        .is_some_and(|(root, _)| same_workspace_root(root, cwd))
}

pub fn undo_last_rewind(cwd: &Path) -> Result<slim_core::checkpoint::RestoreSummary, String> {
    let entry = {
        let mut guard = lock(&LAST_UNDO_CHECKPOINT);
        match guard.take() {
            Some((root, cp)) if same_workspace_root(&root, cwd) => Some((root, cp)),
            other => {
                *guard = other;
                None
            }
        }
    };
    let Some((root, cp)) = entry else {
        return Err("Nenhum rewind recente no disco para desfazer neste projeto.".to_string());
    };
    match slim_core::checkpoint::restore_turn_checkpoint(cwd, "undo", &cp) {
        Ok(summary) => {
            if let Some(next_undo) = summary.undo_checkpoint.clone() {
                *lock(&LAST_UNDO_CHECKPOINT) = Some((root, next_undo));
            }
            Ok(summary)
        }
        Err(err) => {
            *lock(&LAST_UNDO_CHECKPOINT) = Some((root, cp));
            Err(err)
        }
    }
}

fn start_engine(req: &RunRequest) -> Result<Engine, String> {
    let stamp = config_stamp_u64(config_stamp(&req.cwd));
    let trust_epoch = HUB_TRUST_EPOCH.load(Ordering::Relaxed);
    let mut extras = slim_cli::EmbeddedRuntimeExtras {
        stable_tool_envelope: Some(true),
        cache_keep_alive: Some(true),
        shared_mcp: crate::project_hub::shared_mcp(&req.cwd, stamp),
        shared_code_intelligence: crate::project_hub::shared_code_intelligence(&req.cwd, trust_epoch),
        ..Default::default()
    };
    if let Some(sw) = req.swarm.as_ref()
        && let Some((dir, member)) = swarm_dir_member(sw)
    {
        extras.in_process_mcp.push(crate::swarm::inprocess::mcp_server(dir, member));
        extras.readonly_mcp_allowlist.push(sw.server.clone());
    }
    // O `--prompt` não vai como mensagem: ela segue pelo `PreparePrompt`, como no terminal.
    let started = build_args(req, None)
        .and_then(|args| slim_cli::spawn_embedded_runtime_deferred_with_extras(args, req.cwd.clone(), extras).map_err(|e| e.to_string()));
    let (runtime, channels, _) = started.map_err(|e| format!("O Slim não iniciou: {e}"))?;
    ENGINES_STARTED.fetch_add(1, Ordering::Relaxed);
    Ok(Engine { channels, _runtime: runtime })
}

/// Fim de um motor: ninguém mais acha ele, as filas e o runtime caem, e o que chegou enquanto ele
/// fechava abre outro motor.
fn retire(id: u64, msgs: &Receiver<HostMsg>, done: Arc<DoneSignal>, engine: Option<Engine>, mut left: VecDeque<HostMsg>) {
    {
        let mut pool = lock(&POOL);
        if let Some(e) = pool.get_mut(&id) {
            e.tx = None;
            e.idle_since = None;
        }
        recount_jobs(&pool);
        // Sob a trava: quem manda também manda sob ela, então nada chega depois disto.
        while let Ok(m) = msgs.try_recv() {
            left.push_back(m);
        }
    }
    drop(engine);
    {
        let mut pool = lock(&POOL);
        pool.remove(&id);
        recount_jobs(&pool);
    }
    done.mark_done();
    for m in left {
        if let Some(base) = m.base().cloned() {
            route(move || open(base, m));
        }
    }
}

/// O que o motor guarda de uma mensagem para a outra (a conversa é a mesma).
#[derive(Default)]
struct Memory {
    last_todos: Option<String>,
    todo_steps: u64,
    next_page: u64,
    context: (u64, u64),
}

struct Host {
    id: u64,
    engine: Engine,
    msgs: Receiver<HostMsg>,
    done: Arc<DoneSignal>,
    cwd: PathBuf,
    session: Option<String>,
    provider: String,
    model: String,
    effort: String,
    thinking: bool,
    /// O modo do motor (o confirmado, o pedido e o que a conversa quer).
    modes: Modes,
    /// Imagens que o Slim tem anexadas para a próxima mensagem (de uma que não chegou a ir).
    attached: Vec<String>,
    /// Números das mensagens (`PromptAdmission`) e dos comandos "!" mandados a este motor.
    next_prompt: u64,
    next_shell: u64,
    /// Mensagens que chegaram com outra execução em curso: vão quando ela acabar.
    pending: VecDeque<HostMsg>,
    jobs: usize,
    memory: Memory,
    /// A pessoa pediu a lista dos servidores MCP (`/mcp`): a próxima vai para a conversa.
    mcp_asked: bool,
}

/// O modo do motor: o que o Slim confirmou (`ModeChanged`), o último `SetMode` mandado e ainda
/// sem confirmação, e o que a conversa quer (vale quando o motor está parado).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Modes {
    now: OperatingMode,
    sent: Option<OperatingMode>,
    want: Option<OperatingMode>,
}

impl Modes {
    fn new(now: OperatingMode) -> Self {
        Modes { now, sent: None, want: None }
    }

    /// O Slim confirmou um modo.
    fn confirmed(&mut self, mode: OperatingMode) {
        self.now = mode;
        if self.sent == Some(mode) {
            self.sent = None;
        }
    }

    /// Algo vai rodar em `want` (uma mensagem, um comando): o `SetMode` a mandar antes, se o motor
    /// está (ou pode estar, com outro pedido no caminho) em outro modo. O canal é FIFO.
    fn switch_for(&mut self, want: OperatingMode) -> Option<UiCommand> {
        self.want = Some(want);
        (want != self.now || self.sent.is_some()).then(|| {
            self.sent = Some(want);
            UiCommand::SetMode(want)
        })
    }

    /// Motor parado: o `SetMode` para o modo que a conversa quer, se ele está em outro e nada está
    /// no caminho.
    fn sync(&mut self) -> Option<UiCommand> {
        let want = self.want?;
        (want != self.now && self.sent.is_none()).then(|| {
            self.sent = Some(want);
            UiCommand::SetMode(want)
        })
    }

    /// O pedido não vale mais (o Slim recusou, ocupado, ou o motor voltou a ficar parado depois de
    /// uma execução): nada no caminho.
    fn settled(&mut self) {
        self.sent = None;
    }
}

/// Uma execução em curso no motor.
struct Run {
    sub: Option<Sub>,
    st: State,
    /// A mensagem mandada ao Slim: volta a ir se ele estava ocupado com uma execução que começou
    /// sozinho (ver `State::busy`).
    sent: Option<RunRequest>,
    /// Mensagem da pessoa que espera uma execução que o motor começou sozinho: vai quando ela
    /// acabar, e quem mandou recebe o resto dela.
    after: Option<RunRequest>,
    /// `after` foi escrita com essa execução à vista: se ela for parada, a mensagem volta para a
    /// fila do app em vez de sumir.
    queued: bool,
    cancel_at: Option<Instant>,
    cancel_sent: bool,
    /// Pedido de parada mandado antes de a execução começar (o Slim larga a preparação).
    early_cancel: bool,
}

impl Run {
    fn new(sub: Sub, st: State) -> Self {
        Run { sub: Some(sub), st, sent: None, after: None, queued: false, cancel_at: None, cancel_sent: false, early_cancel: false }
    }
}

enum Next {
    Idle,
    Close,
}

enum Peek<T> {
    Empty,
    Item(T),
    Closed,
}

impl<T> Peek<T> {
    fn probe(&mut self, rx: &Receiver<T>) -> bool {
        if !matches!(self, Peek::Empty) {
            return true;
        }
        match rx.try_recv() {
            Ok(v) => {
                *self = Peek::Item(v);
                true
            }
            Err(TryRecvError::Disconnected) => {
                *self = Peek::Closed;
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    fn next(&mut self, rx: &Receiver<T>) -> Result<T, TryRecvError> {
        match std::mem::replace(self, Peek::Empty) {
            Peek::Item(v) => Ok(v),
            Peek::Closed => Err(TryRecvError::Disconnected),
            Peek::Empty => rx.try_recv(),
        }
    }
}

fn coalesce_deltas(out: &mut Vec<AgentEvent>) {
    if out.len() < 2 {
        return;
    }
    let mut merged: Vec<AgentEvent> = Vec::with_capacity(out.len());
    for ev in out.drain(..) {
        match (merged.last_mut(), ev) {
            (Some(AgentEvent::TextDelta(prev)), AgentEvent::TextDelta(next)) => prev.push_str(&next),
            (Some(AgentEvent::ThinkingDelta(prev)), AgentEvent::ThinkingDelta(next)) => prev.push_str(&next),
            (_, ev) => merged.push(ev),
        }
    }
    *out = merged;
}

impl Host {
    fn state(&self) -> State {
        let m = &self.memory;
        State { last_todos: m.last_todos.clone(), todo_steps: m.todo_steps, next_page: m.next_page, context: m.context, ..State::default() }
    }

    fn remember(&mut self, st: &State) {
        self.memory = Memory { last_todos: st.last_todos.clone(), todo_steps: st.todo_steps, next_page: st.next_page, context: st.context };
    }

    fn serve(&mut self, first: HostMsg, cold: Option<String>) {
        // Aberto sem mensagem para um `/compact`, um `!`, prewarm ou um comando: retoma a sessão
        // antes e só atende depois que o Slim confirmar. Retomada recusada não atende nada: sem a
        // sessão, o Slim abriria uma nova, calado, e a conversa seguiria sem o histórico.
        if let Some(id) = cold
            && let Err(why) = self.resume_cold(&id)
        {
            if let Some(kind) = recovery_needed(&why)
                && let Some(sub) = first.sub()
            {
                sub.say(AgentEvent::NeedsRecovery(kind));
            }
            first.refuse(&why);
            return;
        }
        let mut run = match self.answer(first) {
            // Um comando ou prewarm: o motor fica parado esperando a próxima mensagem.
            None => None,
            Some(first) => match self.begin(first, true) {
                Some(r) => Some(r),
                None => return,
            },
        };
        loop {
            let mut r = match run.take() {
                Some(r) => r,
                None => match self.idle() {
                    Some(r) => r,
                    None => return,
                },
            };
            if let Next::Close = self.drive(&mut r) {
                return;
            }
        }
    }

    fn close(self) {
        let Host { id, cwd, session, engine, msgs, done, pending, .. } = self;
        clear_live_subagents(&cwd, session.as_deref());
        retire(id, &msgs, done, Some(engine), pending);
    }

    /// Retoma a sessão `id` no motor que abriu sem mensagem e espera o Slim confirmar: o
    /// `SessionRestored` dela e, logo depois, o aviso que fecha a retomada (assim nenhum aviso da
    /// abertura cai no que vem depois). Os avisos que chegaram na espera vão para a conversa.
    /// `Err`: o motivo (a recusa do Slim, a queda do motor ou o prazo).
    fn resume_cold(&mut self, id: &str) -> Result<(), String> {
        const LOST: &str = "O Slim encerrou antes de retomar a sessão desta conversa.";
        if self.engine.channels.commands.send(UiCommand::ResumeSession { id: id.to_string() }).is_err() {
            return Err(LOST.into());
        }
        let refused = |why: String| format!("O Slim não retomou a sessão desta conversa: {why}");
        let until = Instant::now() + RESUME_WAIT;
        let mut restored: Option<Instant> = None;
        let mut held: Vec<String> = Vec::new();
        let mut peek_ctrl = Peek::Empty;
        let mut peek_data = Peek::Empty;
        loop {
            let ch = &self.engine.channels;
            let mut events: Vec<UiEvent> = Vec::new();
            while let Ok(ev) = peek_ctrl.next(&ch.events) {
                events.push(ev);
            }
            let dead = loop {
                match peek_data.next(&ch.events_data) {
                    Ok(ev) => events.push(ev),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            ch.lane_space.notify();
            let mut closed = false;
            for ev in events {
                match resume_event(ev, id, restored.is_some()) {
                    Resume::Restored => restored = Some(Instant::now()),
                    Resume::Closed => closed = true,
                    Resume::Refused(why) => return Err(refused(why)),
                    Resume::Held(text) => held.push(text),
                    Resume::Other(UiEvent::JobsChanged { jobs }) => self.set_jobs(&jobs),
                    Resume::Other(UiEvent::ModeChanged { mode }) => self.modes.confirmed(mode),
                    Resume::Other(UiEvent::AttachmentsChanged { labels }) => self.attached = labels,
                    Resume::Other(UiEvent::McpServersChanged { servers }) => record_live_mcp(&self.cwd, &servers),
                    Resume::Other(UiEvent::SubagentsChanged { subagents }) => record_live_subagents(&self.cwd, self.session.as_deref(), subagents),
                    Resume::Other(UiEvent::ContextTelemetry {
                        provider,
                        model,
                        system_bytes,
                        tool_schema_bytes,
                        history_bytes,
                        tool_result_bytes,
                        estimated_tokens,
                        context_window_tokens,
                    }) => update_live_context(
                        &self.cwd,
                        self.session.as_deref(),
                        vec![ContextUpdate::Snapshot {
                            provider,
                            model,
                            system_bytes,
                            tool_schema_bytes,
                            history_bytes,
                            tool_result_bytes,
                            estimated_tokens,
                            context_window_tokens,
                        }],
                    ),
                    Resume::Other(UiEvent::CacheDriftDetected { provider: _, model: _, hit_ratio_pct, input_tokens, cache_read_tokens, cause }) => {
                        update_live_context(
                            &self.cwd,
                            self.session.as_deref(),
                            vec![ContextUpdate::Drift(CacheDriftInfo { hit_ratio_pct, input_tokens, cache_read_tokens, cause })],
                        );
                    }
                    Resume::Other(UiEvent::McpAuthorization { name, url, browser_opened }) => self.notice(Notice::McpLogin { name, url: url.expose().to_string(), opened: browser_opened }),
                    Resume::Other(_) => {}
                }
            }
            let settled = restored.is_some_and(|at| closed || at.elapsed() > RESUMED_WAIT);
            if settled {
                for text in held {
                    self.notice(Notice::Text { text, is_error: false });
                }
                return Ok(());
            }
            if dead {
                return Err(held.pop().map_or_else(|| LOST.to_string(), refused));
            }
            let now = Instant::now();
            if now > until {
                return Err(held.pop().map_or_else(|| "O Slim não confirmou a tempo a retomada da sessão desta conversa.".to_string(), refused));
            }
            let wait_for = restored.map_or_else(
                || until.saturating_duration_since(now).min(DRIVE_WAIT_MAX),
                |at| (at + RESUMED_WAIT).saturating_duration_since(now).min(DRIVE_DEADLINE_CAP),
            );
            if !wait_for.is_zero() {
                let _ = self.engine.channels.wake.wait_armed_timeout(wait_for, || {
                    peek_ctrl.probe(&self.engine.channels.events) || peek_data.probe(&self.engine.channels.events_data)
                });
            }
        }
    }

    fn entry<R>(&self, f: impl FnOnce(&mut HostEntry) -> R) -> Option<R> {
        lock(&POOL).get_mut(&self.id).map(f)
    }

    fn register(&mut self, session: String) {
        if self.session.as_deref() != Some(session.as_str()) {
            self.entry(|e| e.session = Some(session.clone()));
            if SUBAGENTS_PRESENT.load(Ordering::Relaxed) > 0 {
                let mut guard = lock(&LIVE_SUBAGENTS);
                if let Some(map) = guard.as_mut()
                    && let Some(list) = map.remove(&(self.cwd.clone(), String::new()))
                {
                    map.insert((self.cwd.clone(), session.clone()), list);
                    drop(guard);
                    crate::agent::wake();
                }
            }
            {
                let mut guard = lock(&LIVE_CONTEXT);
                if let Some(map) = guard.as_mut()
                    && let Some(ctx) = map.remove(&(self.cwd.clone(), String::new()))
                {
                    map.entry((self.cwd.clone(), session.clone())).or_insert(ctx);
                    drop(guard);
                    crate::agent::wake();
                }
            }
            self.session = Some(session);
        }
    }

    fn mark_busy(&self) {
        self.entry(|e| e.idle_since = None);
    }

    fn set_jobs(&mut self, jobs: &[ShellJobInfo]) {
        self.jobs = jobs.iter().filter(|j| running_job(j)).count();
        {
            let mut pool = lock(&POOL);
            if let Some(e) = pool.get_mut(&self.id) {
                note_jobs(e, jobs);
            }
            recount_jobs(&pool);
        }
        crate::agent::wake();
    }

    /// Um comando, prewarm ou troca de modo, que não começam execução: atendidos já (com o motor
    /// parado, depois de passar para o modo que o comando pede). `Some`: o resto, que começa.
    fn answer(&mut self, msg: HostMsg) -> Option<HostMsg> {
        match msg {
            HostMsg::Command { command, mode, .. } => {
                let commands = &self.engine.channels.commands;
                if let Some(set) = mode.and_then(|m| self.modes.switch_for(m)) {
                    let _ = commands.send(set);
                }
                self.command(command);
                None
            }
            HostMsg::Mode(mode) => {
                self.modes.want = Some(mode);
                if let Some(set) = self.modes.sync() {
                    let _ = self.engine.channels.commands.send(set);
                }
                None
            }
            HostMsg::Prewarm => None,
            m => Some(m),
        }
    }

    /// Manda ao Slim um comando que ele atende em qualquer fase (com execução, no modo dela).
    fn command(&mut self, command: UiCommand) {
        if matches!(command, UiCommand::McpRefresh) {
            self.mcp_asked = true;
        }
        let _ = self.engine.channels.commands.send(command);
    }

    /// Aviso para a conversa deste motor fora de uma resposta (ver `take_notices`).
    fn notice(&self, n: Notice) {
        if let Some(s) = &self.session {
            lock(&NOTICES).push((self.cwd.clone(), s.clone(), n));
            crate::agent::wake();
        }
    }

    /// A saída de um job pedida pela pessoa, com o comando dele.
    fn job_notice(&self, id: String, text: String) {
        let command = self.entry(|e| e.job_list.iter().chain(&e.job_done).find(|j| j.id == id).map(|j| j.command.clone())).flatten().unwrap_or_default();
        self.notice(Notice::JobOutput { id, command, text });
    }

    /// A lista dos servidores MCP vai para a conversa só quando a pessoa pediu (`/mcp`).
    fn mcp_notice(&mut self, text: String) {
        if std::mem::take(&mut self.mcp_asked) {
            self.notice(Notice::Text { text, is_error: false });
        }
    }

    /// A conversa recebe o id da sessão em toda mensagem (a mesma sessão continua).
    fn greet(&self, sub: &Sub) {
        if let Some(s) = &self.session {
            sub.say(AgentEvent::SessionId(s.clone()));
        }
    }

    /// Manda a mensagem como o terminal manda (`PreparePrompt`, com o `@arquivo` anexado pelo
    /// Slim, as notas dos "!" e o fim dos jobs). Antes, modelo/esforço (se mudou ao vivo), modo e
    /// imagens: a mensagem só vai quando o Slim confirmar modo/imagens (ver `Gate`). `false`: caiu.
    fn send_prompt(&mut self, req: &RunRequest, st: &mut State, out: &mut Vec<AgentEvent>) -> bool {
        let parts = split_attachments(&self.cwd, &prompt_text(req));
        out.extend(parts.notes.into_iter().map(AgentEvent::Raw));
        self.next_prompt += 1;
        let admission = PromptAdmission { id: PromptId(self.next_prompt), generation: PromptGeneration(0), origin: PromptOrigin::Direct };
        reset_for_prompt(st);
        st.admission = Some(admission);
        st.echo = true;
        let prompt = UiCommand::PreparePrompt { prompt: parts.text, admission };
        let mut gate = Gate { mode: None, images: 0, refused: false, prompt: None, since: Instant::now() };
        let commands = &self.engine.channels.commands;
        let want_model = req.model.trim();
        let want_effort = AgentKind::Slim.effort_for(&req.effort);
        if self.provider != req.provider || self.model != want_model || self.effort != want_effort {
            if let Some(cmd) = live_model_command(&req.provider, want_model, want_effort) {
                if commands.send(cmd).is_err() {
                    return false;
                }
                self.provider = req.provider.clone();
                self.model = want_model.to_string();
                self.effort = want_effort.to_string();
            }
        }
        if self.thinking != req.show_thinking {
            if commands.send(UiCommand::SetThinkingDisplay { show: req.show_thinking }).is_err() {
                return false;
            }
            self.thinking = req.show_thinking;
        }
        let want = mode_of(req);
        if let Some(set) = self.modes.switch_for(want) {
            if commands.send(set).is_err() {
                return false;
            }
            gate.mode = Some(want);
        }
        // Imagens que o Slim ainda tem de uma mensagem que não foi (as mesmas): não anexa de novo.
        let labels: Vec<String> = parts.images.iter().map(|p| image_label(p)).collect();
        let skip = if labels.starts_with(&self.attached) { self.attached.len() } else { 0 };
        if skip == 0 && !self.attached.is_empty() {
            out.push(AgentEvent::Raw(format!("O Slim ainda tinha anexadas imagens de uma mensagem que não foi ({}): elas vão junto desta.", self.attached.join(", "))));
        }
        for p in &parts.images[skip..] {
            if commands.send(UiCommand::AttachImage(p.to_string_lossy().into_owned())).is_err() {
                return false;
            }
            gate.images += 1;
        }
        if gate.mode.is_none() && gate.images == 0 {
            return commands.send(prompt).is_ok();
        }
        gate.prompt = Some(prompt);
        st.gate = Some(gate);
        true
    }

    /// Começa o que chegou para o motor parado. `None`: fechar. `first`: o motor acabou de abrir
    /// para isto; se ele já caiu, a execução mostra o porquê (em vez de abrir outro motor).
    fn begin(&mut self, msg: HostMsg, first: bool) -> Option<Run> {
        match msg {
            HostMsg::Shutdown => None,
            // Atendidos antes de chegar aqui (ver `answer`); se chegarem, o motor segue parado.
            m @ (HostMsg::Command { .. } | HostMsg::Mode(_) | HostMsg::Prewarm) => {
                let _ = self.answer(m);
                self.idle()
            }
            HostMsg::Prompt { req, sub } => {
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                let mut run = Run::new(sub, self.state());
                let mut out = Vec::new();
                if !self.send_prompt(&req, &mut run.st, &mut out) && !first {
                    // O motor caiu: a mensagem abre outro quando este fechar.
                    let sub = run.sub.take()?;
                    self.pending.push_front(HostMsg::Prompt { req, sub });
                    return None;
                }
                if let Some(sub) = &run.sub {
                    self.greet(sub);
                    for ev in out {
                        sub.say(ev);
                    }
                }
                run.sent = Some(req);
                Some(run)
            }
            HostMsg::Compact { base, instructions, sub } => {
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                if self.engine.channels.commands.send(UiCommand::Compact { instructions: instructions.clone() }).is_err() && !first {
                    self.pending.push_front(HostMsg::Compact { base, instructions, sub });
                    return None;
                }
                self.greet(&sub);
                let mut st = self.state();
                st.compact = true;
                Some(Run::new(sub, st))
            }
            HostMsg::Shell { base, command, sub } => {
                sub.attach_wake(&self.engine.channels.wake);
                self.mark_busy();
                let want = mode_of(&base);
                let commands = &self.engine.channels.commands;
                // O Slim só roda o "!" no automático e explica a recusa nos outros modos.
                let mut ok = self.modes.switch_for(want).is_none_or(|set| commands.send(set).is_ok());
                self.next_shell += 1;
                let request_id = self.next_shell;
                ok = ok && commands.send(UiCommand::RunUserShell { request_id, command: command.clone() }).is_ok();
                if !ok && !first {
                    self.pending.push_front(HostMsg::Shell { base, command, sub });
                    return None;
                }
                self.greet(&sub);
                let mut st = self.state();
                st.shell = Some(request_id);
                Some(Run::new(sub, st))
            }
        }
    }

    /// Motor parado: espera a próxima mensagem, acompanha os jobs, passa adiante os avisos e
    /// adota a execução que ele começar sozinho (um job terminou). `None`: fechar.
    fn idle(&mut self) -> Option<Run> {
        let since = Instant::now();
        mark_idle(self.id, since);
        // Um `SetMode` de antes da execução já foi confirmado nela ou recusado.
        self.modes.settled();
        let mut peek_msg = Peek::Empty;
        let mut peek_ctrl = Peek::Empty;
        let mut peek_data = Peek::Empty;
        loop {
            if let Some(m) = self.pending.pop_front() {
                return self.begin(m, false);
            }
            let msg = match peek_msg.next(&self.msgs) {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return None,
            };
            // Comandos, prewarm e trocas de modo não começam execução: atendidos já.
            let msg = msg.and_then(|m| self.answer(m));
            // Antes de começar a mensagem: o motor pode ter acabado de começar uma execução sozinho.
            let (start, dead) = self.idle_events(&mut peek_ctrl, &mut peek_data);
            if let Some((st, out)) = start {
                let mut run = self.adopt(st, out);
                match msg {
                    Some(HostMsg::Prompt { req, sub }) => self.join(&mut run, req, sub),
                    Some(HostMsg::Shutdown) => {
                        self.abort(&mut run);
                        return None;
                    }
                    Some(m) => self.pending.push_back(m),
                    None => {}
                }
                return Some(run);
            }
            if let Some(m) = msg {
                if dead {
                    self.pending.push_front(m);
                    return None;
                }
                return self.begin(m, false);
            }
            if dead {
                return None;
            }
            // A conversa quer outro modo (a troca chegou com o motor ocupado, ou o Slim recusou).
            if let Some(set) = self.modes.sync() {
                let _ = self.engine.channels.commands.send(set);
            }
            // Fecha por ociosidade ou login trocado, conferindo a caixa sob a trava: quem acabou
            // de mandar uma mensagem também mandou sob ela.
            let mut wait = IDLE_WAIT_MAX;
            let leave = {
                let mut pool = lock(&POOL);
                match pool.get_mut(&self.id) {
                    Some(e) if idle_expired(e, since) => match peek_msg.next(&self.msgs) {
                        Ok(m) => Err(m),
                        Err(_) => {
                            e.tx = None;
                            recount_jobs(&pool);
                            Ok(true)
                        }
                    },
                    Some(e) => {
                        wait = idle_wait(e, since, Instant::now());
                        Ok(false)
                    }
                    None => Ok(true),
                }
            };
            match leave {
                Ok(true) => return None,
                Ok(false) => {}
                // Fora da trava: atender pode mexer no conjunto dos motores.
                Err(m) => {
                    if let Some(m) = self.answer(m) {
                        return self.begin(m, false);
                    }
                }
            }
            let _ = self.engine.channels.wake.wait_armed_timeout(wait, || {
                peek_msg.probe(&self.msgs)
                    || peek_ctrl.probe(&self.engine.channels.events)
                    || peek_data.probe(&self.engine.channels.events_data)
            });
        }
    }

    /// Os eventos do motor parado. Devolve a execução que ele começou sozinho, se começou, e se
    /// ele caiu.
    fn idle_events(&mut self, peek_ctrl: &mut Peek<UiEvent>, peek_data: &mut Peek<UiEvent>) -> (Option<(State, Vec<AgentEvent>)>, bool) {
        let ch = &self.engine.channels;
        let mut events: Vec<UiEvent> = Vec::new();
        while let Ok(ev) = peek_ctrl.next(&ch.events) {
            events.push(ev);
        }
        let dead = loop {
            match peek_data.next(&ch.events_data) {
                Ok(ev) => {
                    let started = matches!(ev, UiEvent::RunStarted { .. } | UiEvent::PromptRunStarted { .. });
                    events.push(ev);
                    // O resto já é da execução que começou.
                    if started {
                        break false;
                    }
                }
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        ch.lane_space.notify();
        let mut start = None;
        let mut forked = false;
        for ev in events {
            match ev {
                UiEvent::JobsChanged { jobs } => self.set_jobs(&jobs),
                // Outra sessão no lugar da desta conversa: o motor fecha (ver `SESSION_FORKED`).
                UiEvent::SessionSnapshot { session_id, .. } if self.forks(&session_id.0) => {
                    self.notice(Notice::Text { text: SESSION_FORKED.into(), is_error: true });
                    forked = true;
                }
                UiEvent::SessionSnapshot { session_id, .. } | UiEvent::SessionRestored { session_id, .. } => self.register(session_id.0.to_string()),
                UiEvent::ModeChanged { mode } => self.modes.confirmed(mode),
                UiEvent::AttachmentsChanged { labels } => self.attached = labels,
                // O app já diz isso ao mostrar a execução que o job acordou; a retomada, a conversa já mostra.
                UiEvent::Notification { message } if message.starts_with(JOB_WAKE) || message == RESUMED || message.starts_with(MODEL_APPLIED_PREFIX) => {}
                // A troca de modo pedida com o motor parado chegou junto de uma execução que ele
                // começou sozinho: fica para quando ela acabar.
                UiEvent::Notification { message } if message == BUSY_MODE && self.modes.sent.is_some() => self.modes.settled(),
                UiEvent::Notification { message } => {
                    // A confiança no projeto mudou: o LSP só relê ao abrir, então o motor parado
                    // fecha (a próxima mensagem abre outro), como o terminal pede para reiniciar.
                    if TRUST_CHANGED.iter().any(|t| message.starts_with(t)) {
                        self.entry(|e| e.stale = true);
                    }
                    self.notice(Notice::Text { text: message, is_error: false });
                }
                UiEvent::RunFailed { run_id: None, message } => self.notice(Notice::Text { text: message, is_error: true }),
                UiEvent::JobOutput { id, output, .. } => self.job_notice(id, output.text),
                UiEvent::McpServersChanged { servers } => {
                    record_live_mcp(&self.cwd, &servers);
                    self.mcp_notice(mcp_lines(&servers));
                }
                UiEvent::SubagentsChanged { subagents } => {
                    record_live_subagents(&self.cwd, self.session.as_deref(), subagents);
                }
                UiEvent::ContextTelemetry {
                    provider,
                    model,
                    system_bytes,
                    tool_schema_bytes,
                    history_bytes,
                    tool_result_bytes,
                    estimated_tokens,
                    context_window_tokens,
                } => update_live_context(
                    &self.cwd,
                    self.session.as_deref(),
                    vec![ContextUpdate::Snapshot {
                        provider,
                        model,
                        system_bytes,
                        tool_schema_bytes,
                        history_bytes,
                        tool_result_bytes,
                        estimated_tokens,
                        context_window_tokens,
                    }],
                ),
                UiEvent::CacheDriftDetected { hit_ratio_pct, input_tokens, cache_read_tokens, cause, .. } => update_live_context(
                    &self.cwd,
                    self.session.as_deref(),
                    vec![ContextUpdate::Drift(CacheDriftInfo { hit_ratio_pct, input_tokens, cache_read_tokens, cause })],
                ),
                UiEvent::UsageBreakdown { uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, .. } => update_live_context(
                    &self.cwd,
                    self.session.as_deref(),
                    vec![ContextUpdate::Usage { uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens }],
                ),
                UiEvent::McpAuthorization { name, url, browser_opened } => self.notice(Notice::McpLogin { name, url: url.expose().to_string(), opened: browser_opened }),
                ev @ (UiEvent::RunStarted { .. } | UiEvent::PromptRunStarted { .. }) => start = Some(ev),
                _ => {}
            }
        }
        if forked {
            return (None, true);
        }
        let start = start.map(|ev| {
            let (mut st, mut out) = (self.state(), Vec::new());
            project(ev, &mut st, &mut out);
            (st, out)
        });
        (start, dead)
    }

    /// O Slim informou uma sessão nova diferente da que este motor já tinha: a retomada não valeu
    /// e ele abriu outra (a conversa seguiria sem o histórico, numa sessão que ninguém enxerga).
    fn forks(&self, id: &str) -> bool {
        self.session.as_deref().is_some_and(|s| s != id)
    }

    /// Execução que o motor começou sozinho: vai para a conversa dela pelo `take_adopted`.
    fn adopt(&mut self, st: State, out: Vec<AgentEvent>) -> Run {
        self.mark_busy();
        let (handle, mut sub) = pair();
        sub.adopted = true;
        sub.attach_wake(&self.engine.channels.wake);
        match &self.session {
            Some(s) => {
                sub.say(AgentEvent::SessionId(s.clone()));
                for ev in out {
                    sub.say(ev);
                }
                lock(&ADOPTED).push((self.cwd.clone(), s.clone(), handle));
                crate::agent::wake();
            }
            None => drop(handle),
        }
        Run::new(sub, st)
    }

    /// A pessoa mandou uma mensagem enquanto o motor trabalhava sozinho: ela recebe o resto
    /// desta execução e a mensagem vai logo depois, sem um "Concluído" no meio.
    fn join(&self, run: &mut Run, req: RunRequest, sub: Sub) {
        sub.attach_wake(&self.engine.channels.wake);
        if let Some(old) = run.sub.replace(sub) {
            old.finish(Some(0));
        }
        if let Some(sub) = &run.sub {
            self.greet(sub);
            // Pedido que ninguém viu (a execução não estava sendo mostrada) volta a aparecer.
            for (id, a) in &run.st.asks {
                sub.say(AgentEvent::Ask { id: id.clone(), kind: a.kind, text: a.text.clone(), options: a.options.clone() });
            }
        }
        run.after = Some(req);
        run.queued = true;
    }

    /// Para a execução (fechar o app, conversa apagada, quem pediu sumiu) antes de fechar o motor.
    fn abort(&self, run: &mut Run) {
        let _ = self.engine.channels.commands.send(UiCommand::CancelRun);
        if let Some(sub) = run.sub.take() {
            sub.finish(None);
        }
    }

    /// Fim de uma execução: as mensagens que o Slim não chegou a receber voltam para a fila do app.
    /// A que esperava esta execução também, a menos que a pessoa tenha parado a execução dela.
    fn finish(&mut self, run: &mut Run, end: End) {
        self.remember(&run.st);
        if let Some(sub) = run.sub.take() {
            requeue(run, &sub, end != End::Cancelled);
            sub.finish(if end == End::Cancelled { None } else { Some(0) });
        }
    }

    fn drive(&mut self, run: &mut Run) -> Next {
        let mut out = Vec::new();
        let mut peek_msg = Peek::Empty;
        let mut peek_ctl = Peek::Empty;
        let mut peek_ctrl = Peek::Empty;
        let mut peek_data = Peek::Empty;
        loop {
            loop {
                match peek_msg.next(&self.msgs) {
                    Ok(HostMsg::Prompt { req, sub }) if run.after.is_none() && run.sub.as_ref().is_none_or(|s| s.adopted) => self.join(run, req, sub),
                    Ok(msg @ (HostMsg::Prompt { .. } | HostMsg::Compact { .. } | HostMsg::Shell { .. })) => self.pending.push_back(msg),
                    // Com execução, o comando vai no modo dela (o Slim recusa trocar no meio, como no
                    // terminal); a troca de modo fica para quando o motor parar.
                    Ok(HostMsg::Command { command, .. }) => self.command(command),
                    Ok(HostMsg::Mode(mode)) => self.modes.want = Some(mode),
                    Ok(HostMsg::Prewarm) => {}
                    Ok(HostMsg::Shutdown) | Err(TryRecvError::Disconnected) => {
                        self.abort(run);
                        return Next::Close;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            // Some(true): fechar o motor; Some(false): só parar de encaminhar.
            let mut stop = None;
            if let Some(sub) = &run.sub {
                loop {
                    match peek_ctl.next(&sub.ctl) {
                        Ok(Ctl::Cancel) => {
                            run.cancel_at.get_or_insert_with(Instant::now);
                        }
                        Ok(Ctl::Reply(id, r)) => {
                            let command = answer(&mut run.st, &id, r);
                            run.st.cmds.extend(command);
                        }
                        Ok(Ctl::Steer(text)) => steer(&mut run.st, text),
                        Ok(Ctl::Retry) => run.st.cmds.push(UiCommand::RetryProvider),
                        // Fechar o app ou apagar a sessão: encerra já.
                        Ok(Ctl::Shutdown) => {
                            stop = Some(true);
                            break;
                        }
                        // O dono largou a execução. A que o motor começou sozinho segue sem ser mostrada.
                        Err(TryRecvError::Disconnected) => {
                            stop = Some(!sub.adopted);
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
            }
            match stop {
                Some(true) => {
                    self.abort(run);
                    return Next::Close;
                }
                Some(false) => run.sub = None,
                None => {}
            }
            let ch = &self.engine.channels;
            let mut dead = false;
            while let Ok(ev) = peek_ctrl.next(&ch.events) {
                project(ev, &mut run.st, &mut out);
            }
            while run.st.end.is_none() {
                match peek_data.next(&ch.events_data) {
                    Ok(ev) => project(ev, &mut run.st, &mut out),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        dead = true;
                        if run.st.end.is_none() {
                            fail(&mut run.st, &mut out, "O Slim encerrou sem concluir a resposta.".into());
                        }
                        break;
                    }
                }
            }
            if run.st.end.is_some() {
                // O que o Slim devolve à fila no fim vem pela fila de controle, antes do fim.
                while let Ok(ev) = peek_ctrl.next(&ch.events) {
                    project(ev, &mut run.st, &mut out);
                }
            }
            // Libera quem estava esperando espaço nas filas do Slim.
            ch.lane_space.notify();
            for command in take_commands(&mut run.st) {
                let _ = ch.commands.send(command);
            }
            if run.st.end.is_none() && run.st.refused.is_some_and(|t| t.elapsed() > REFUSAL_WAIT) {
                fail(&mut run.st, &mut out, "O Slim não aceitou a mensagem.".into());
            }
            if let Some(g) = run.st.gate.take_if(|g| g.since.elapsed() > GATE_WAIT)
                && !g.refused
                && run.st.end.is_none()
            {
                fail(&mut run.st, &mut out, "O Slim não confirmou o modo e as imagens da mensagem a tempo.".into());
            }
            // A saída completa das ferramentas não chegou a tempo: fica a prévia.
            if run.st.deferred.as_ref().is_some_and(|(_, at)| at.elapsed() > PAGE_WAIT) {
                flush_pages(&mut run.st, &mut out);
            }
            if let Some(s) = run.st.session.take() {
                if self.forks(&s) {
                    // A conversa não troca de sessão calada: a mensagem para (sem resposta sem o
                    // histórico) e o motor fecha; a próxima abre a sessão dela de novo.
                    out.retain(|e| !matches!(e, AgentEvent::SessionId(id) if *id == s));
                    let stop = match run.st.admission.filter(|_| !run.st.running) {
                        Some(admission) => UiCommand::CancelPromptPreparation { admission },
                        None => UiCommand::CancelRun,
                    };
                    let _ = self.engine.channels.commands.send(stop);
                    if run.st.end.is_none() {
                        flush_pages(&mut run.st, &mut out);
                        fail(&mut run.st, &mut out, SESSION_FORKED.into());
                    }
                    run.st.dead = true;
                } else {
                    self.register(s);
                }
            }
            if std::mem::take(&mut run.st.no_provider) {
                self.entry(|e| e.no_login = true);
            }
            if let Some(jobs) = run.st.jobs.take() {
                self.set_jobs(&jobs);
            }
            if let Some(mode) = run.st.mode.take() {
                self.modes.confirmed(mode);
            }
            if let Some(notes) = run.st.notes.take() {
                self.entry(|e| e.shell_notes = notes);
            }
            if let Some(labels) = run.st.attached.take() {
                self.attached = labels;
            }
            for n in std::mem::take(&mut run.st.notices) {
                match n {
                    Notice::JobOutput { id, text, .. } => self.job_notice(id, text),
                    n => self.notice(n),
                }
            }
            if let Some(views) = run.st.mcp_views.take() {
                record_live_mcp(&self.cwd, &views);
            }
            if let Some(subagents) = run.st.subagents.take() {
                record_live_subagents(&self.cwd, self.session.as_deref(), subagents);
            }
            if !run.st.context_updates.is_empty() {
                update_live_context(&self.cwd, self.session.as_deref(), std::mem::take(&mut run.st.context_updates));
            }
            if let Some(text) = run.st.mcp.take() {
                self.mcp_notice(text);
            }
            // O Slim estava numa execução que começou sozinho: a mensagem vai quando ela acabar.
            if std::mem::take(&mut run.st.busy) && run.after.is_none() {
                run.after = run.sent.take();
            }
            dead |= run.st.dead;
            let ended = run.st.end;
            if ended.is_some() && run.after.is_some() {
                out.retain(|e| !matches!(e, AgentEvent::Done { .. }));
            }
            coalesce_deltas(&mut out);
            // Só sinal de vida não muda nada na tela: o vigia de agente parado lê na volta de
            // 1 s do app (`App::next_poll`), sem um quadro inteiro redesenhado por batida.
            let any = out.iter().any(|e| *e != AgentEvent::Beat);
            let mut lost = false;
            if let Some(sub) = &run.sub {
                for ev in out.drain(..) {
                    if !sub.say(ev) {
                        lost = true;
                        break;
                    }
                }
            }
            out.clear();
            if lost {
                if run.sub.as_ref().is_some_and(|s| s.adopted) {
                    run.sub = None;
                } else {
                    self.abort(run);
                    return Next::Close;
                }
            }
            if any {
                crate::agent::wake();
            }
            if let Some(end) = ended {
                if !dead
                    && end != End::Cancelled
                    && let Some(req) = run.after.take()
                {
                    // Acabou a execução que o motor começou sozinho: agora a mensagem da pessoa.
                    run.queued = false;
                    if self.send_prompt(&req, &mut run.st, &mut out) {
                        run.sent = Some(req);
                        continue;
                    }
                    // O motor caiu antes de receber a mensagem: ela volta para a fila do app e
                    // abre outro motor.
                    out.clear();
                    run.after = Some(req);
                    self.finish(run, End::Failed);
                    return Next::Close;
                }
                self.finish(run, end);
                // A mensagem falhou antes de o Slim criar a sessão: ninguém acha este motor (a
                // próxima mensagem abre outro), então ele não fica parado à toa com MCP e LSP.
                let orphan = self.session.is_none() && self.jobs == 0;
                return if dead || orphan { Next::Close } else { Next::Idle };
            }
            if let Some(at) = run.cancel_at {
                let st = &mut run.st;
                if !st.running && st.shell.is_none() {
                    if st.gate.take().is_some() {
                        // A mensagem nem foi ao Slim (esperava o modo e as imagens): para aqui.
                        flush_pages(st, &mut out);
                        st.end = Some(End::Cancelled);
                    } else if let Some(admission) = st.admission
                        && !run.early_cancel
                    {
                        // O Slim larga a preparação da mensagem (a renovação do login, por exemplo)
                        // ou, se ela já começou, a própria execução (e ignora o `CancelRun` que
                        // vier depois, que sem isso forçaria o fim).
                        run.early_cancel = self.engine.channels.commands.send(UiCommand::CancelPromptPreparation { admission }).is_ok();
                    }
                } else if !run.cancel_sent {
                    run.cancel_sent = self.engine.channels.commands.send(UiCommand::CancelRun).is_ok();
                }
                // O Slim não fechou o turno a tempo: quem pediu não espera mais.
                if at.elapsed() > STOP_GRACE {
                    if let Some(sub) = run.sub.take() {
                        requeue(run, &sub, false);
                        sub.finish(None);
                    }
                    // Com jobs rodando, o motor fica por eles (no terminal a parada também não
                    // fecha o motor, os jobs nem o MCP): a execução segue sem ser mostrada até o
                    // Slim confirmar o fim, e uma mensagem nova espera por ela. Sem job, fecha.
                    if self.jobs > 0 {
                        run.cancel_at = None;
                        continue;
                    }
                    return Next::Close;
                }
            }
            if run.st.end.is_some() || !run.st.cmds.is_empty() {
                continue;
            }
            let now = Instant::now();
            let deadline = [
                run.st.refused.map(|t| (t + REFUSAL_WAIT).saturating_duration_since(now)),
                run.st.gate.as_ref().filter(|g| !g.refused).map(|g| (g.since + GATE_WAIT).saturating_duration_since(now)),
                run.st.deferred.as_ref().map(|(_, at)| (*at + PAGE_WAIT).saturating_duration_since(now)),
                run.cancel_at.map(|at| (at + STOP_GRACE).saturating_duration_since(now)),
            ]
            .into_iter()
            .flatten()
            .min();
            let wait_for = match deadline {
                Some(d) => d.min(DRIVE_DEADLINE_CAP),
                None => DRIVE_WAIT_MAX,
            };
            if !wait_for.is_zero() {
                let _ = self.engine.channels.wake.wait_armed_timeout(wait_for, || {
                    let ctl_ready = run.sub.as_ref().is_some_and(|s| peek_ctl.probe(&s.ctl));
                    peek_msg.probe(&self.msgs)
                        || ctl_ready
                        || peek_ctrl.probe(&self.engine.channels.events)
                        || peek_data.probe(&self.engine.channels.events_data)
                });
            }
        }
    }
}

/// A mensagem que esperava a execução volta para a fila do app (sai da conversa, que a mostra de
/// novo quando ela for): quando o motor caiu, ou quando a pessoa a escreveu com a execução que o
/// motor começou sozinho à vista (`queued`). `always`: a execução não foi parada pela pessoa.
/// As mensagens em trânsito que o Slim não chegou a receber voltam sempre (como o terminal
/// devolve à fila as que a execução não entregou).
fn requeue(run: &mut Run, sub: &Sub, always: bool) {
    for text in std::mem::take(&mut run.st.steers).into_iter().chain(std::mem::take(&mut run.st.steer_backlog)) {
        sub.say(AgentEvent::Requeue { text, shown: false });
    }
    if (always || run.queued)
        && let Some(req) = run.after.take()
    {
        sub.say(AgentEvent::Requeue { text: req.prompt, shown: true });
    }
}

/// Os comandos a mandar ao Slim. Depois do fim da execução, uma mensagem em trânsito não vai
/// (o Slim a responderia sem execução, tarde demais): fica guardada e volta para a fila no fim, ou
/// vai com a próxima mensagem desta mesma execução.
fn take_commands(st: &mut State) -> Vec<UiCommand> {
    let cmds = std::mem::take(&mut st.cmds);
    if st.end.is_none() {
        return cmds;
    }
    let mut out = Vec::with_capacity(cmds.len());
    for c in cmds {
        match c {
            UiCommand::Steer(text) => {
                if let Some(i) = st.steers.iter().rposition(|t| *t == text) {
                    st.steers.remove(i);
                }
                st.steer_backlog.push(text);
            }
            c => out.push(c),
        }
    }
    out
}

/// Zera o que é de uma mensagem antes de mandar outra na mesma execução.
fn reset_for_prompt(st: &mut State) {
    st.end = None;
    st.running = false;
    st.refused = None;
    st.ours = false;
    st.busy = false;
    st.gate = None;
    st.admission = None;
    st.shell = None;
    st.cache_read = 0;
    st.cache_write = 0;
    st.last_compaction = None;
}

fn image_label(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// A lista do `/mcp` em português, um servidor por linha.
fn mcp_lines(servers: &[McpServerView]) -> String {
    if servers.is_empty() {
        return "Nenhum servidor MCP configurado para este projeto.".into();
    }
    let mut out = String::from("Servidores MCP:");
    for s in servers {
        let status = match s.status {
            McpStatusView::Disabled => "desativado",
            McpStatusView::Disconnected => "desconectado",
            McpStatusView::Connecting => "conectando",
            McpStatusView::Ready => "conectado",
            McpStatusView::Failed => "falhou",
            McpStatusView::Untrusted => "bloqueado: o projeto ainda não é confiável (/mcp trust)",
            McpStatusView::NeedsAuth => "precisa entrar (/mcp login NOME)",
        };
        out.push_str(&format!("\n• {} ({}) · {status}", s.name, s.transport));
        if let Some(n) = s.tools {
            out.push_str(&format!(" · {n} ferramenta{}", if n == 1 { "" } else { "s" }));
        }
        if let Some(e) = s.error.as_deref().filter(|e| !e.trim().is_empty()) {
            out.push_str(&format!(" · {}", e.lines().next().unwrap_or("")));
        }
    }
    out
}

/// O agente de teste: sempre a mesma conversa curta (sessão, texto, um comando e o fim), sem
/// rede nem custo.
fn mock(req: &RunRequest, tx: &Sender<AgentEvent>) {
    let first = req.prompt.lines().next().unwrap_or("");
    let events = [
        AgentEvent::SessionId("mock-session-1".into()),
        AgentEvent::Text("Vou listar os arquivos do projeto.".into()),
        AgentEvent::ToolStart { id: "t1".into(), name: "Bash".into(), input: "{\n  \"command\": \"ls\"\n}".into() },
        AgentEvent::ToolEnd { id: "t1".into(), output: "Cargo.toml\nsrc".into(), is_error: false },
        AgentEvent::Text(format!("Recebi: {first}")),
        AgentEvent::Done { summary: "1,2 s, 2 passos".into(), is_error: false },
        AgentEvent::Exited { code: Some(0), stderr_tail: String::new() },
    ];
    for ev in events {
        if tx.send(ev).is_err() {
            break;
        }
    }
    crate::agent::wake();
}

/// Ver `agent::spawn_silent`: não manda nada e termina com qualquer pedido (parar, fechar) ou
/// depois de `seconds`.
pub fn spawn_silent(seconds: u32) -> std::io::Result<RunHandle> {
    let (_tx, rx) = channel();
    let (ctl_tx, ctl_rx) = channel::<Ctl>();
    let done = DoneSignal::new();
    let control = Control { tx: Some(ctl_tx), done: done.clone(), wake: Arc::new(Mutex::new(None)) };
    std::thread::Builder::new().name("slim-desktop-calado".into()).spawn(move || {
        let _ = ctl_rx.recv_timeout(Duration::from_secs(seconds.into()));
        done.mark_done();
    })?;
    Ok(RunHandle::new(rx, control))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Completed,
    Failed,
    Cancelled,
}

/// Pedido do agente esperando a pessoa (ou já respondido, para reabrir se o Slim recusar).
#[derive(Clone)]
struct Asked {
    request_id: InteractionRequestId,
    kind: AskKind,
    text: String,
    options: Vec<String>,
}

/// Saída completa de uma ferramenta chegando em páginas: guarda o começo e o fim (o erro costuma
/// estar no fim) e conta o que ficou de fora do meio.
#[derive(Default)]
struct Page {
    call: String,
    head: String,
    tail: String,
    total: usize,
    head_tail_direct: Option<String>,
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

impl Page {
    fn push(&mut self, text: &str) {
        let half = MAX_TOOL_OUTPUT / 2;
        self.total = self.total.saturating_add(text.len());
        let cut = floor_boundary(text, half.saturating_sub(self.head.len()));
        self.head.push_str(&text[..cut]);
        self.tail.push_str(&text[cut..]);
        // Corta de vez em quando (não a cada página): o fim nunca passa de duas metades.
        if self.tail.len() > 2 * half {
            let from = ceil_boundary(&self.tail, self.tail.len() - half);
            self.tail.drain(..from);
        }
    }

    fn text(mut self) -> String {
        if let Some(direct) = self.head_tail_direct.take() {
            return direct;
        }
        let half = MAX_TOOL_OUTPUT / 2;
        let kept = self.head.len() + self.tail.len();
        if kept == self.total && kept <= MAX_TOOL_OUTPUT {
            return self.head + &self.tail;
        }
        if self.tail.len() > half {
            let from = ceil_boundary(&self.tail, self.tail.len() - half);
            self.tail.drain(..from);
        }
        let omitted = self.total.saturating_sub(self.head.len() + self.tail.len());
        format!("{}\n… ({omitted} caracteres omitidos) …\n{}", self.head, self.tail)
    }
}

/// Corta um texto longo guardando o começo e o fim.
pub(crate) fn clip_ends(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut p = Page::default();
    p.push(s);
    p.text()
}

#[derive(Default)]
struct State {
    running: bool,
    /// Saída de cada ferramenta (a prévia, depois a completa), guardada até o fim dela.
    outputs: HashMap<String, String>,
    /// O Slim devolveu a mensagem sem iniciar; o motivo chega no aviso seguinte.
    refused: Option<Instant>,
    /// Pedidos esperando a pessoa, pelo id mostrado.
    asks: HashMap<String, Asked>,
    /// Pedidos já respondidos, até o Slim confirmar.
    answered: HashMap<String, Asked>,
    /// Chamadas da ferramenta `todo` do Slim em curso (id → argumentos): só aparecem se falharem,
    /// porque a lista em si chega por `TodoChanged`.
    todo_calls: HashMap<String, String>,
    /// Última lista de tarefas mostrada (JSON), para não repetir o mesmo passo.
    last_todos: Option<String>,
    /// Quantas listas já viraram passo; dá um id próprio a cada versão.
    todo_steps: u64,
    /// Tokens desta mensagem (entrada, saída), somados dos pedidos ao provedor.
    tokens: (u64, u64),
    end: Option<End>,
    /// Páginas pedidas ao Slim (id do pedido → saída sendo juntada).
    pages: HashMap<u64, Page>,
    next_page: u64,
    /// Fins de ferramenta esperando a saída completa: id da chamada → (nome, deu certo).
    held: HashMap<String, (String, bool)>,
    /// Fim da execução esperando as páginas que faltam, e desde quando.
    deferred: Option<(UiEvent, Instant)>,
    /// Comandos para o Slim pedidos ao traduzir (páginas, mensagens em trânsito).
    cmds: Vec<UiCommand>,
    /// Linhas acrescentadas e tiradas de cada edição, do resumo do Slim.
    edit_stats: HashMap<String, (usize, usize)>,
    /// O Slim ainda vai repetir o texto da mensagem que começou esta execução.
    echo: bool,
    /// Mensagens em trânsito mandadas e ainda sem confirmação, na ordem.
    steers: VecDeque<String>,
    /// Mensagens em trânsito escritas antes de a execução começar.
    steer_backlog: Vec<String>,
    /// Mensagens em trânsito que o Slim confirmou (já estão na conversa).
    shown: Vec<String>,
    paused: bool,
    activity: Option<String>,
    /// Contexto usado e janela do modelo, como o Slim estima.
    context: (u64, u64),
    /// Execução de um `/compact`.
    compact: bool,
    /// Sessão que o Slim acabou de informar (o motor se registra com ela).
    session: Option<String>,
    /// Jobs informados durante a execução.
    jobs: Option<Vec<ShellJobInfo>>,
    /// Erro fatal: o motor fecha depois desta execução.
    dead: bool,
    /// A mensagem mandada ao Slim (cada uma tem o seu número) e se a execução dela começou.
    admission: Option<PromptAdmission>,
    ours: bool,
    /// A mensagem esperando o Slim confirmar o modo e as imagens.
    gate: Option<Gate>,
    /// O Slim recusou a mensagem porque estava numa execução que começou sozinho.
    busy: bool,
    /// Modo e imagens anexadas que o Slim informou (o motor guarda).
    mode: Option<OperatingMode>,
    attached: Option<Vec<String>>,
    /// Chamadas que começaram e ainda não deram saída: o progresso delas vira atividade.
    live_tools: HashSet<String>,
    /// Comando "!" da pessoa em curso (número do pedido), se ele chegou a rodar e o aviso que o
    /// Slim deu antes (a recusa, se ele não rodou).
    shell: Option<u64>,
    shell_ran: bool,
    shell_note: Option<String>,
    /// A saída de um `!` passou a esperar a próxima mensagem dentro do motor (`true`), ou uma
    /// mensagem a levou (`false`); o motor guarda.
    notes: Option<bool>,
    /// Para fora da conversa: a saída de um job, o login de um servidor MCP, a lista do `/mcp`.
    notices: Vec<Notice>,
    mcp: Option<String>,
    mcp_views: Option<Vec<McpServerView>>,
    subagents: Option<Vec<SubagentInfo>>,
    /// O turno do agente acabou (`AssistantEnded`): o próximo texto é outra mensagem dele.
    text_ended: bool,
    /// O raciocínio do ciclo acabou (`ThinkingEnded`): o próximo é outro bloco.
    thinking_ended: bool,
    /// A mensagem falhou porque o Slim abriu sem login do provedor (o motor guarda).
    no_provider: bool,
    /// Tokens lidos e escritos em prompt cache nesta execução.
    cache_read: u64,
    cache_write: u64,
    /// Última compactação aplicada nesta execução: `(tokens_before, tokens_after, duration_ms)`.
    last_compaction: Option<(u64, u64, u64)>,
    context_updates: Vec<ContextUpdate>,
}

/// A mensagem só vai ao Slim depois que ele confirma o modo pedido (`ModeChanged`) e responde a
/// cada imagem (`AttachmentsChanged` ou o aviso do erro): uma troca recusada não deixa a
/// mensagem rodar no modo errado, e uma imagem que não entrou falha a mensagem.
struct Gate {
    mode: Option<OperatingMode>,
    images: usize,
    /// O Slim estava ocupado: as respostas que faltam são contadas, mas a mensagem não vai.
    refused: bool,
    prompt: Option<UiCommand>,
    since: Instant,
}

/// Respondeu tudo o que a mensagem esperava: ela vai (a menos que o Slim tenha recusado).
fn open_gate(st: &mut State) {
    if st.gate.as_ref().is_some_and(|g| g.mode.is_none() && g.images == 0)
        && let Some(g) = st.gate.take()
        && !g.refused
        && let Some(prompt) = g.prompt
    {
        st.cmds.push(prompt);
    }
}

/// Avisos do Slim quando não anexa uma imagem (`AttachImage`).
fn image_refused(message: &str) -> bool {
    message.starts_with("image: ") || message.starts_with("Image limit reached") || message.ends_with("does not accept images")
}

/// Fim da linha "Concluído": os tokens da mensagem, no formato que `session_tokens` lê.
fn done_summary(st: &State) -> String {
    match st.tokens {
        (0, 0) => String::new(),
        (i, o) => {
            let mut base = format!("{} tokens de entrada, {} de saída", int_br(i), int_br(o));
            if st.cache_read > 0 && i > 0 {
                let pct = ((u128::from(st.cache_read) * 100) / u128::from(i)).min(100);
                base.push_str(&format!(" · {pct}% cache"));
            }
            base
        }
    }
}

fn fail(st: &mut State, out: &mut Vec<AgentEvent>, message: String) {
    out.push(AgentEvent::Error(message));
    st.end = Some(End::Failed);
}

/// Fins que esperam a saída completa das ferramentas (o cancelamento não espera).
fn waits_for_pages(ev: &UiEvent) -> bool {
    matches!(
        ev,
        UiEvent::RunCompleted { .. }
            | UiEvent::PromptRunCompleted { .. }
            | UiEvent::RunStopped { .. }
            | UiEvent::PromptRunStopped { .. }
            | UiEvent::RunFailed { .. }
            | UiEvent::PromptRunFailed { .. }
            | UiEvent::UserShellFinished { .. }
    )
}

/// O motivo de uma conexão pausada à espera de "tentar de novo" (`/retry` no terminal).
fn paused_reason(label: &str) -> Option<String> {
    let rest = label.strip_prefix("Conexão pausada")?;
    let reason = match rest.split_once("Esc para cancelar · ") {
        Some((_, r)) => r,
        None => rest.rsplit(" · ").next().unwrap_or(""),
    };
    Some(reason.trim().to_string())
}

/// A execução voltou a andar depois de uma pausa da conexão.
fn resumes(ev: &UiEvent) -> bool {
    match ev {
        UiEvent::ProviderPhaseChanged { label, .. } => paused_reason(label).is_none(),
        UiEvent::AssistantDelta { .. } | UiEvent::ThinkingDelta { .. } | UiEvent::ToolStarted { .. } | UiEvent::RetryScheduled { .. } => true,
        other => other.is_run_terminal() || matches!(other, UiEvent::PromptRunCompleted { .. } | UiEvent::PromptRunStopped { .. } | UiEvent::PromptRunCancelled { .. } | UiEvent::PromptRunFailed { .. }),
    }
}

/// Fase do pedido ao provedor em português (o terminal mostra em inglês).
fn is_job_completed_toast(message: &str) -> bool {
    let trimmed = message.trim();
    trimmed.starts_with("shell-") && trimmed.contains(" · concluído")
}

fn phase_label(phase: slim_core::ProviderPhase, label: &str) -> String {
    use slim_core::ProviderPhase as P;
    match phase {
        P::Compacting if label == "Compacting context" => "Resumindo o contexto".into(),
        P::Connecting if label == "Connecting to provider" => "Conectando ao provedor".into(),
        P::HeadersReceived => "Esperando o primeiro byte do provedor".into(),
        P::FirstByte => "Conexão aberta, esperando o conteúdo".into(),
        P::FirstSemantic => "O provedor está respondendo".into(),
        P::PreparingTool => match label.strip_prefix("Preparing tool") {
            // O programa do modo Code, como o terminal diz ("Preparando programa · 1,2 KB").
            Some(rest) if rest.starts_with(" · codemode") => format!("Preparando programa{}", &rest[" · codemode".len()..]),
            Some(rest) => format!("Preparando ferramenta{rest}"),
            None => label.into(),
        },
        _ => label.into(),
    }
}

fn activity(st: &mut State, out: &mut Vec<AgentEvent>, label: String) {
    if !label.trim().is_empty() && st.activity.as_deref() != Some(label.as_str()) {
        st.activity = Some(label.clone());
        out.push(AgentEvent::Activity(label));
    }
}

/// O resumo de entrada que o Slim manda ("path=src/a.rs · +3 -1", "command=ls · limit 600s")
/// no formato que a conversa lê (`{"path":…,"added":3,"removed":1}`); o que não se reconhece fica
/// como texto. Devolve também as linhas da edição, quando vêm.
fn tool_input(name: &str, summary: &str) -> (String, Option<(usize, usize)>) {
    let parsed = summary.rsplit_once(" · +").and_then(|(body, rest)| {
        let (a, r) = rest.split_once(" -")?;
        Some((body, (a.parse().ok()?, r.parse().ok()?)))
    });
    let (body, stats) = match parsed {
        Some((body, stats)) => (body, Some(stats)),
        None => (summary, None),
    };
    let body = match body.rsplit_once(" · limit ") {
        Some((b, _)) if name == "shell" => b,
        _ => body,
    };
    // O "!" da pessoa: "! comando".
    if name == "shell"
        && let Some(command) = body.strip_prefix("! ")
    {
        return (serde_json::json!({ "command": command }).to_string(), stats);
    }
    let Some((key, value)) = body.split_once('=') else { return (summary.to_string(), stats) };
    let key = match key {
        "path" | "file" => "path",
        "command" | "program" => "command",
        "pattern" | "glob" => "pattern",
        "query" => "query",
        "url" => "url",
        _ => return (summary.to_string(), stats),
    };
    let mut v = serde_json::Map::new();
    v.insert(key.into(), value.into());
    if let Some((a, r)) = stats {
        v.insert("added".into(), a.into());
        v.insert("removed".into(), r.into());
    }
    (serde_json::Value::Object(v).to_string(), stats)
}

/// As linhas mudadas de uma edição que deu certo, como patch (`@@ -a +b @@`, `-`, `+`).
fn diff_input(diff: &slim_core::ToolEditDiff, stats: Option<(usize, usize)>) -> String {
    let mut patch = String::new();
    for h in &diff.hunks {
        patch.push_str(&format!("@@ -{0},{1} +{0},{2} @@\n", h.start_line, h.removed.len(), h.added.len()));
        for l in &h.removed {
            patch.push('-');
            patch.push_str(l);
            patch.push('\n');
        }
        for l in &h.added {
            patch.push('+');
            patch.push_str(l);
            patch.push('\n');
        }
    }
    // O Slim mostra só parte do diff (o resto passou do limite): o cartão diz que falta.
    if diff.truncated {
        patch.push_str("@@ diff cortado: linhas omitidas @@\n");
    }
    let (added, removed) = stats.unwrap_or_else(|| diff.hunks.iter().fold((0, 0), |(a, r), h| (a + h.added.len(), r + h.removed.len())));
    serde_json::json!({ "path": diff.path, "added": added, "removed": removed, "patch": patch }).to_string()
}

fn request_page(st: &mut State, page: Page, handle: ContentHandle, cursor: Option<PageCursor>) {
    st.next_page += 1;
    let n = st.next_page;
    let cmd = if cursor.is_none() {
        UiCommand::RequestContentHeadTail {
            handle,
            request_id: ContentRequestId(n),
            max_bytes: MAX_TOOL_OUTPUT,
        }
    } else {
        UiCommand::RequestContentPage {
            handle,
            request_id: ContentRequestId(n),
            cursor,
        }
    };
    st.cmds.push(cmd);
    st.pages.insert(n, page);
}

/// A saída completa chegou (ou não vai chegar): o fim da ferramenta, se esperava, sai agora.
fn page_done(st: &mut State, out: &mut Vec<AgentEvent>, page: Page, complete: bool) {
    let call = page.call.clone();
    if complete && (page.total > 0 || page.head_tail_direct.is_some()) {
        st.outputs.insert(call.clone(), page.text());
    }
    if !st.pages.values().any(|p| p.call == call)
        && let Some((name, success)) = st.held.remove(&call)
    {
        end_tool(st, out, call, name, success);
    }
    if st.pages.is_empty()
        && let Some((ev, _)) = st.deferred.take()
    {
        project(ev, st, out);
    }
}

/// Sem esperar mais: os fins de ferramenta saem com a prévia e o fim da execução segue.
fn flush_pages(st: &mut State, out: &mut Vec<AgentEvent>) {
    st.pages.clear();
    let mut held: Vec<(String, (String, bool))> = st.held.drain().collect();
    held.sort();
    for (call, (name, success)) in held {
        end_tool(st, out, call, name, success);
    }
    if let Some((ev, _)) = st.deferred.take() {
        project(ev, st, out);
    }
}

fn end_tool(st: &mut State, out: &mut Vec<AgentEvent>, id: String, name: String, success: bool) {
    let output = st.outputs.remove(&id).unwrap_or_default();
    match st.todo_calls.remove(&id) {
        // A lista já virou passo pelo `TodoChanged`.
        Some(_) if success => {}
        // Falhou: o passo aparece como qualquer ferramenta, para o erro ficar visível.
        Some(input) => {
            out.push(AgentEvent::ToolStart { id: id.clone(), name, input });
            out.push(AgentEvent::ToolEnd { id, output, is_error: true });
        }
        None => out.push(AgentEvent::ToolEnd { id, output, is_error: !success }),
    }
}

/// Mensagem em trânsito: vai para o Slim se a execução já começou; senão, quando começar.
fn steer(st: &mut State, text: String) {
    if st.running && st.end.is_none() {
        st.cmds.push(UiCommand::Steer(text.clone()));
        st.steers.push_back(text);
    } else {
        st.steer_backlog.push(text);
    }
}

/// A execução começou: as mensagens em trânsito escritas antes vão agora.
fn started(st: &mut State, out: &mut Vec<AgentEvent>) {
    st.running = true;
    st.refused = None;
    for text in std::mem::take(&mut st.steer_backlog) {
        steer(st, text);
    }
    out.push(AgentEvent::Beat);
}

fn take_item(list: &mut Vec<String>, text: &str) -> bool {
    match list.iter().position(|t| t == text) {
        Some(i) => {
            list.remove(i);
            true
        }
        None => false,
    }
}

/// Traduz um evento do Slim em eventos da conversa.
fn project(ev: UiEvent, st: &mut State, out: &mut Vec<AgentEvent>) {
    // Fim com saídas completas de ferramenta ainda chegando: espera por elas (até `PAGE_WAIT`).
    if waits_for_pages(&ev) && !st.pages.is_empty() {
        if st.deferred.is_none() {
            st.deferred = Some((ev, Instant::now()));
        }
        return;
    }
    if st.paused && resumes(&ev) {
        st.paused = false;
        out.push(AgentEvent::Paused(None));
    }
    match ev {
        UiEvent::SessionSnapshot { session_id, .. } | UiEvent::SessionRestored { session_id, .. } => {
            let id = session_id.0.to_string();
            st.session = Some(id.clone());
            out.push(AgentEvent::SessionId(id));
        }
        UiEvent::PromptRunStarted { admission, .. } => {
            if st.admission == Some(admission) {
                st.ours = true;
            }
            // A mensagem leva a saída dos "!" que esperava (o despertar de um job não leva).
            st.notes = Some(false);
            started(st, out);
        }
        UiEvent::RunStarted { .. } => started(st, out),
        // Texto de um turno novo (sem ferramenta entre os dois): outra mensagem, como no terminal.
        UiEvent::AssistantDelta { text } if st.text_ended && !text.is_empty() => {
            st.text_ended = false;
            out.push(AgentEvent::Text(text));
        }
        UiEvent::AssistantDelta { text } => out.push(AgentEvent::TextDelta(text)),
        UiEvent::AssistantEnded => st.text_ended = true,
        // Raciocínio de um ciclo novo (o turno anterior fechou o dele sem ferramenta no meio, como
        // no reparo de argumentos): outro bloco, como no terminal. Só espaço não abre bloco.
        UiEvent::ThinkingDelta { text } if st.thinking_ended => {
            if !text.trim().is_empty() {
                st.thinking_ended = false;
                out.push(AgentEvent::Thinking(text));
            }
        }
        UiEvent::ThinkingDelta { text } => out.push(AgentEvent::ThinkingDelta(text)),
        UiEvent::ThinkingEnded => st.thinking_ended = true,
        UiEvent::ToolStarted { call_id, name, arguments_summary, .. } if name == "todo" => {
            st.todo_calls.insert(call_id.0.to_string(), arguments_summary);
        }
        UiEvent::ToolStarted { call_id, name, arguments_summary, .. } => {
            let id = call_id.0.to_string();
            st.live_tools.insert(id.clone());
            if st.shell.is_some() {
                st.shell_ran = true;
            }
            let (input, stats) = tool_input(&name, &arguments_summary);
            if let Some(stats) = stats {
                st.edit_stats.insert(id.clone(), stats);
            }
            out.push(AgentEvent::ToolStart { id, name, input });
        }
        UiEvent::ToolOutput { call_id, output, content_handle, .. } => {
            let id = call_id.0.to_string();
            st.live_tools.remove(&id);
            st.outputs.insert(id.clone(), clip_ends(&output, MAX_TOOL_OUTPUT));
            // O evento traz só a primeira linha: a saída inteira vem do Slim em páginas.
            if let Some(handle) = content_handle {
                request_page(st, Page { call: id, ..Page::default() }, handle, None);
            }
            out.push(AgentEvent::Beat);
        }
        UiEvent::ToolDiff { call_id, diff, .. } => {
            let id = call_id.0.to_string();
            let input = diff_input(&diff, st.edit_stats.get(&id).copied());
            out.push(AgentEvent::ToolInput { id, input });
        }
        // Uma chamada que o programa do modo Code fez (`slim.read`, `mcp.servidor.tool`): a linha
        // dela abriu com `ToolStarted`; o fim traz a saída, o diff de uma edição e o resultado,
        // como o terminal aplica (saída, diff, fim).
        UiEvent::ToolStepEnded { batch_id, call_id, name, success, duration_ms, output, diff } => {
            project(UiEvent::ToolOutput { batch_id: batch_id.clone(), call_id: call_id.clone(), name: name.clone(), output, content_handle: None }, st, out);
            if let Some(diff) = diff {
                project(UiEvent::ToolDiff { batch_id: batch_id.clone(), call_id: call_id.clone(), diff }, st, out);
            }
            project(UiEvent::ToolEnded { batch_id, call_id, name, success, duration_ms }, st, out);
        }
        UiEvent::ToolEnded { call_id, name, success, .. } => {
            let id = call_id.0.to_string();
            st.live_tools.remove(&id);
            if st.pages.values().any(|p| p.call == id) {
                st.held.insert(id, (name, success));
            } else {
                end_tool(st, out, id, name, success);
            }
        }
        UiEvent::ContentPageLoaded { handle, request_id, cursor, text, next_cursor } => {
            if let Some(mut page) = st.pages.remove(&request_id.0) {
                if page.total == 0 && cursor.is_none() && next_cursor.is_none() {
                    page.head_tail_direct = Some(text);
                    page_done(st, out, page, true);
                } else {
                    page.push(&text);
                    match next_cursor {
                        Some(cursor) if page.total < PAGE_CAP => request_page(st, page, handle, Some(cursor)),
                        _ => page_done(st, out, page, true),
                    }
                }
            }
        }
        UiEvent::ContentPageFailed { request_id, .. } => {
            if let Some(page) = st.pages.remove(&request_id.0) {
                page_done(st, out, page, false);
            }
        }
        UiEvent::TodoChanged { items } => todo_step(st, out, &items),
        UiEvent::RunCompleted { .. } | UiEvent::PromptRunCompleted { .. } => {
            // Como o terminal: o fim com tarefas da lista ainda abertas não passa calado.
            let open = if st.compact { 0 } else { open_todos(st) };
            if open > 0 {
                out.push(AgentEvent::Raw(format!("Execução encerrada; {open} tarefa(s) registrada(s) continuam pendentes.")));
            }
            out.push(AgentEvent::Done { summary: done_summary(st), is_error: false });
            st.end = Some(End::Completed);
        }
        UiEvent::RunStopped { message, .. } | UiEvent::PromptRunStopped { message, .. } => {
            if message.contains("Provider safety filter refused")
                || message.contains("Provider response was filtered")
            {
                fail(
                    st,
                    out,
                    "O filtro de segurança deste modelo bloqueou a resposta com base no contexto da conversa. Troque para outro modelo ou compacte/inicie uma nova sessão — tentar de novo no mesmo modelo costuma bater no mesmo filtro e reescrever o cache à toa.".into(),
                );
            } else {
                fail(st, out, format!("O Slim parou antes de concluir: {message}"));
            }
        }
        UiEvent::RunCancelled { .. } | UiEvent::PromptRunCancelled { .. } => {
            flush_pages(st, out);
            st.end = Some(End::Cancelled);
        }
        UiEvent::FatalError { message, .. } => {
            st.dead = true;
            fail(st, out, message);
        }
        UiEvent::RunFailed { message, .. } | UiEvent::PromptRunFailed { message, .. } => fail(st, out, message),
        // A mensagem não chegou a rodar: o motivo é o erro dela. Ocupado com uma execução que
        // começou sozinho, o Slim recusa e a mensagem vai quando essa acabar.
        UiEvent::PromptPreparationFailed { admission, message } if st.admission == Some(admission) => {
            if message == BUSY_PROMPT && !st.ours {
                st.busy = true;
            } else if message == NO_PROVIDER {
                st.no_provider = true;
                fail(st, out, NO_PROVIDER_PT.into());
            } else {
                fail(st, out, message);
            }
        }
        // Skill sem tarefa ("/revisar"): o motivo vem no aviso seguinte, como numa recusa.
        UiEvent::PromptPreparationHandled { admission, .. } if st.admission == Some(admission) => st.refused = Some(Instant::now()),
        UiEvent::PromptPreparationCancelled { admission } if st.admission == Some(admission) => {
            flush_pages(st, out);
            st.end = Some(End::Cancelled);
        }
        UiEvent::ModeChanged { mode } => {
            st.mode = Some(mode);
            if let Some(g) = st.gate.as_mut()
                && g.mode == Some(mode)
            {
                g.mode = None;
            }
            open_gate(st);
        }
        UiEvent::AttachmentsChanged { labels } => {
            if !labels.is_empty()
                && let Some(g) = st.gate.as_mut()
            {
                g.images = g.images.saturating_sub(1);
            }
            st.attached = Some(labels);
            open_gate(st);
        }
        UiEvent::Notification { message } if st.gate.as_ref().is_some_and(|g| g.images > 0 && !g.refused) && image_refused(&message) => {
            st.gate = None;
            fail(st, out, format!("O Slim não anexou a imagem da mensagem: {message}"));
        }
        UiEvent::Notification { message } if st.gate.is_some() && (message == BUSY_MODE || message == BUSY) => {
            if let Some(g) = st.gate.as_mut() {
                g.refused = true;
                if message == BUSY_MODE {
                    g.mode = None;
                } else {
                    g.images = g.images.saturating_sub(1);
                }
            }
            st.busy = true;
            open_gate(st);
        }
        // Um "!" que terminou: sem ter rodado, o aviso de antes é a recusa.
        UiEvent::UserShellFinished { request_id } if st.shell == Some(request_id) => {
            st.shell = None;
            let note = st.shell_note.take();
            if st.shell_ran {
                st.notes = Some(true);
                out.extend(note.map(AgentEvent::Raw));
                out.push(AgentEvent::Done { summary: String::new(), is_error: false });
                st.end = Some(End::Completed);
            } else {
                fail(st, out, note.unwrap_or_else(|| "O Slim não rodou o comando.".into()));
            }
        }
        UiEvent::JobOutput { id, output, .. } => st.notices.push(Notice::JobOutput { id, command: String::new(), text: output.text }),
        UiEvent::McpServersChanged { servers } => {
            st.mcp = Some(mcp_lines(&servers));
            st.mcp_views = Some(servers);
        }
        UiEvent::SubagentsChanged { subagents } => {
            st.subagents = Some(subagents);
        }
        UiEvent::McpAuthorization { name, url, browser_opened } => st.notices.push(Notice::McpLogin { name, url: url.expose().to_string(), opened: browser_opened }),
        UiEvent::RestoreDraft { .. } if !st.running => st.refused = Some(Instant::now()),
        // O Slim recusou uma mensagem em trânsito (caixa cheia): ela volta para a fila do app.
        UiEvent::Notification { message } if message == STEER_LIMIT => {
            if let Some(text) = st.steers.pop_front() {
                out.push(AgentEvent::Requeue { text, shown: false });
            }
        }
        // A retomada pelo `ResumeSession` já foi confirmada antes (ver `Host::resume_cold`).
        UiEvent::Notification { message } if message == RESUMED => {}
        // O `/compact` (ou a mensagem) sem login do provedor.
        UiEvent::Notification { message } if message == NO_PROVIDER && !st.running && (st.refused.is_some() || st.compact) => {
            st.no_provider = true;
            fail(st, out, NO_PROVIDER_PT.into());
        }
        UiEvent::Notification { message } if st.refused.is_some() => fail(st, out, message),
        // `/compact` que não chegou a rodar ("Already compacted", "Nothing to compact"). O aviso
        // do MCP que chega sozinho depois de abrir não é a resposta dele.
        UiEvent::Notification { message } if st.compact && !st.running && !opening_notice(&message) => {
            out.push(AgentEvent::Raw(message));
            out.push(AgentEvent::Done { summary: String::new(), is_error: false });
            st.end = Some(End::Completed);
        }
        UiEvent::Notification { message } if st.shell.is_some() && !st.shell_ran && !opening_notice(&message) => st.shell_note = Some(message),
        // Respostas a um pedido de parada que chegou antes ou depois da preparação: nada a dizer.
        UiEvent::Notification { message } if message == "No prompt preparation is active" || message == "No matching prompt preparation is active" => {}
        // O app já diz isso ao mostrar a execução que o job acordou, e os concluídos já aparecem na barra de jobs.
        UiEvent::Notification { message } if message.starts_with(JOB_WAKE) || is_job_completed_toast(&message) || message.starts_with(MODEL_APPLIED_PREFIX) => {}
        UiEvent::Notification { message } => out.push(AgentEvent::Raw(message)),
        // O Slim repete a mensagem que começou a execução, com o que foi junto dela (os arquivos
        // anexados, a saída dos "!"); as seguintes confirmam as em trânsito.
        UiEvent::UserMessageAdded { text } if st.echo => {
            st.echo = false;
            out.extend(echo_attachments(&text).map(AgentEvent::Raw));
        }
        UiEvent::UserMessageAdded { .. } => {
            if let Some(text) = st.steers.pop_front() {
                st.shown.push(text.clone());
                out.push(AgentEvent::Steered(text));
            }
        }
        // Mensagem em trânsito que o Slim não chegou a entregar (ou sem execução para receber).
        UiEvent::QueuedUserAdded { text, .. } => {
            let shown = take_item(&mut st.shown, &text);
            if !shown && let Some(i) = st.steers.iter().position(|t| *t == text) {
                st.steers.remove(i);
            }
            out.push(AgentEvent::Requeue { text, shown });
        }
        UiEvent::InteractionAcknowledged { request_id, accepted, message } => {
            let id = request_id.0.to_string();
            let asked = st.answered.remove(&id);
            if !accepted {
                out.push(AgentEvent::Raw(format!("O Slim não aceitou a resposta: {message}")));
                // Uma pergunta volta a esperar a pessoa (o agente continua esperando por ela).
                if let Some(a) = asked.filter(|a| a.kind == AskKind::Question) {
                    out.push(AgentEvent::Ask { id: id.clone(), kind: a.kind, text: a.text.clone(), options: a.options.clone() });
                    st.asks.insert(id, a);
                }
            }
        }
        UiEvent::RetryScheduled { attempt, limit, wait_ms, reason } => {
            let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
            out.push(AgentEvent::Raw(format!("O provedor falhou{why}; tentativa {attempt} de {limit} em {} s.", wait_ms.div_ceil(1000))));
        }
        UiEvent::CompactionState { tokens_before, tokens_after, duration_ms, .. } => {
            st.last_compaction = Some((tokens_before, tokens_after, duration_ms));
            st.context_updates.push(ContextUpdate::Compacted(tokens_before, tokens_after, duration_ms));
        }
        UiEvent::CompactionCompleted => {
            let notice = match st.last_compaction.take() {
                Some((before, after, duration_ms)) if before > 0 && duration_ms < 50 => {
                    format!(
                        "O Slim resumiu a conversa instantaneamente ({} → {} tokens).",
                        int_br(before),
                        int_br(after)
                    )
                }
                Some((before, after, duration_ms)) if before > 0 => {
                    let secs = duration_ms as f64 / 1000.0;
                    format!(
                        "O Slim resumiu a conversa para caber no contexto ({} → {} tokens · {:.1}s).",
                        int_br(before),
                        int_br(after),
                        secs
                    )
                }
                _ => "O Slim resumiu a conversa para caber no contexto.".into(),
            };
            out.push(AgentEvent::Raw(notice));
        }
        // Pedidos à pessoa: vão para a tela e esperam a resposta (ver `answer`).
        UiEvent::QuestionRequired { request_id, question, options, .. } => {
            let options: Vec<String> = options.into_iter().map(|o| if o.description.is_empty() { o.label } else { format!("{}\n{}", o.label, o.description) }).collect();
            ask(st, out, request_id, AskKind::Question, question, options);
        }
        UiEvent::InputRequired { request_id, prompt, options, .. } => ask(st, out, request_id, AskKind::Input, prompt, options),
        UiEvent::ApprovalRequired { request_id, summary, .. } => ask(st, out, request_id, AskKind::Approval, summary, Vec::new()),
        // Cada pedido ao provedor informa o que gastou (em partes e no fim): tudo soma.
        UiEvent::UsagePartial { input_tokens, output_tokens } | UiEvent::Usage { input_tokens, output_tokens } => {
            st.tokens = (st.tokens.0.saturating_add(input_tokens), st.tokens.1.saturating_add(output_tokens));
            out.push(AgentEvent::Beat);
        }
        UiEvent::UsageBreakdown { uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, .. } => {
            st.cache_read = st.cache_read.saturating_add(cache_read_tokens);
            st.cache_write = st.cache_write.saturating_add(cache_write_tokens);
            st.context_updates.push(ContextUpdate::Usage { uncached_input_tokens, cache_read_tokens, cache_write_tokens, output_tokens });
        }
        UiEvent::ContextTelemetry {
            provider,
            model,
            system_bytes,
            tool_schema_bytes,
            history_bytes,
            tool_result_bytes,
            estimated_tokens,
            context_window_tokens,
        } => {
            st.context_updates.push(ContextUpdate::Snapshot {
                provider,
                model,
                system_bytes,
                tool_schema_bytes,
                history_bytes,
                tool_result_bytes,
                estimated_tokens,
                context_window_tokens,
            });
        }
        UiEvent::CacheDriftDetected { hit_ratio_pct, input_tokens, cache_read_tokens, cause, .. } => {
            st.context_updates.push(ContextUpdate::Drift(CacheDriftInfo { hit_ratio_pct, input_tokens, cache_read_tokens, cause }));
        }
        UiEvent::UsageEstimate { context_tokens, context_window_tokens, .. } | UiEvent::UsageEstimateForRun { context_tokens, context_window_tokens, .. } => {
            let now = (context_tokens, context_window_tokens);
            if context_window_tokens > 0 && now != st.context {
                st.context = now;
                out.push(AgentEvent::Context { used: context_tokens, window: context_window_tokens });
            }
        }
        UiEvent::ProviderPhaseChanged { phase, label, elapsed_ms } => match paused_reason(&label) {
            Some(reason) if !st.paused => {
                st.paused = true;
                out.push(AgentEvent::Paused(Some(reason)));
            }
            Some(_) => {}
            None => {
                let before = out.len();
                activity(st, out, phase_label(phase, &label));
                if out.len() == before && elapsed_ms > 0 && phase == slim_core::ProviderPhase::PreparingTool {
                    out.push(AgentEvent::Beat);
                }
            }
        },
        UiEvent::ActivityChanged { label } => {
            let before = out.len();
            let label = if label == "Checking authentication" { "Conferindo o login".to_string() } else { label };
            activity(st, out, label);
            if out.len() == before {
                out.push(AgentEvent::Beat);
            }
        }
        UiEvent::JobsChanged { jobs } => st.jobs = Some(jobs),
        // A última linha do comando que roda (o shell, o MCP) aparece como o que o agente faz agora.
        // O progresso que chega depois da saída (os fatos do processo) não reabre a atividade.
        UiEvent::ToolProgress { call_id, name, preview, .. } => {
            out.push(AgentEvent::Beat);
            let line = preview.trim();
            if st.live_tools.contains(call_id.0.as_ref()) && !line.is_empty() {
                activity(st, out, format!("{name}: {line}"));
            }
        }
        UiEvent::ThinkingStarted => {
            activity(st, out, "Pensando".into());
            out.push(AgentEvent::Beat);
        }
        _ => {}
    }
}

/// O que o Slim diz que foi junto da mensagem (as linhas finais do eco dele: "[arquivo · caminho ·
/// tamanho · truncado]" e "[shell · comando]"), para a pessoa ver. As imagens já aparecem no texto
/// como "[imagem: …]". `None`: nada foi junto.
fn echo_attachments(echo: &str) -> Option<String> {
    let lines: Vec<&str> = echo.lines().rev().take_while(|l| l.ends_with(']') && (l.starts_with("[arquivo · ") || l.starts_with("[shell · "))).collect();
    if lines.is_empty() {
        return None;
    }
    let mut out = String::from("Foi junto com a mensagem:");
    for line in lines.into_iter().rev() {
        let body = &line[1..line.len() - 1];
        if let Some(command) = body.strip_prefix("shell · ") {
            out.push_str(&format!("\n• a saída de !{command}"));
            continue;
        }
        let file = body.strip_prefix("arquivo · ").unwrap_or(body);
        let (file, cut) = match file.strip_suffix(" · truncado") {
            Some(f) => (f, true),
            None => (file, false),
        };
        let (path, size) = file.rsplit_once(" · ").unwrap_or((file, ""));
        out.push_str(&format!("\n• {path}"));
        match (size.is_empty(), cut) {
            (false, true) => out.push_str(&format!(" ({size}: cortado, o modelo recebeu só o começo do arquivo)")),
            (false, false) => out.push_str(&format!(" ({size})")),
            (true, true) => out.push_str(" (cortado: o modelo recebeu só o começo do arquivo)"),
            (true, false) => {}
        }
    }
    Some(out)
}

/// Tarefas da última lista que não foram concluídas nem canceladas.
fn open_todos(st: &State) -> usize {
    let Some(list) = st.last_todos.as_deref().and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()) else { return 0 };
    list["todos"].as_array().map_or(0, |items| items.iter().filter(|i| matches!(i["status"].as_str(), Some("pending" | "in_progress"))).count())
}

/// A lista de tarefas do Slim vira um passo `todo_write` no formato que a conversa já lê
/// (`{"todos":[{"content","status"}]}`). Lista vazia ou igual à anterior não gera passo.
fn todo_step(st: &mut State, out: &mut Vec<AgentEvent>, items: &[slim_tui::api::TodoItemView]) {
    use slim_tui::api::TodoItemStatus;
    if items.is_empty() {
        return;
    }
    let todos: Vec<serde_json::Value> = items
        .iter()
        .map(|item| {
            let status = match item.status {
                TodoItemStatus::InProgress => "in_progress",
                TodoItemStatus::Completed => "completed",
                TodoItemStatus::Cancelled => "cancelled",
                // Bloqueado continua por fazer no plano.
                TodoItemStatus::Pending | TodoItemStatus::Blocked => "pending",
            };
            serde_json::json!({"content": item.title, "status": status})
        })
        .collect();
    let input = serde_json::json!({ "todos": todos }).to_string();
    if st.last_todos.as_deref() == Some(input.as_str()) {
        return;
    }
    st.last_todos = Some(input.clone());
    st.todo_steps += 1;
    let id = format!("slim-todo-{}", st.todo_steps);
    out.push(AgentEvent::ToolStart { id: id.clone(), name: "todo_write".into(), input });
    out.push(AgentEvent::ToolEnd { id, output: String::new(), is_error: false });
}

fn ask(st: &mut State, out: &mut Vec<AgentEvent>, request_id: InteractionRequestId, kind: AskKind, text: String, options: Vec<String>) {
    let id = request_id.0.to_string();
    st.asks.insert(id.clone(), Asked { request_id, kind, text: text.clone(), options: options.clone() });
    out.push(AgentEvent::Ask { id, kind, text, options });
}

/// Resposta livre no tamanho que o Slim aceita (cortada numa fronteira de caractere); vazia vira
/// "não quis responder".
fn fit_answer(text: &str) -> String {
    let max = slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES;
    let cut = &text[..floor_boundary(text, max)];
    if cut.trim().is_empty() { DECLINED.to_string() } else { cut.to_string() }
}

/// Traduz a resposta da pessoa no comando do Slim. Pergunta nunca é recusada (o agente ficaria
/// esperando): o que não é uma opção da lista vai como resposta livre. Permissão e informação
/// que não cabem no pedido recusam.
fn answer(st: &mut State, id: &str, r: Reply) -> Option<UiCommand> {
    let asked = st.asks.remove(id)?;
    let request_id = asked.request_id.clone();
    let label = |i: usize| asked.options.get(i).map(|o| o.lines().next().unwrap_or("").to_string()).filter(|o| !o.trim().is_empty());
    let command = match (asked.kind, r) {
        (AskKind::Approval, Reply::Approve) => UiCommand::Approve { request_id },
        (AskKind::Question, r) => {
            let answer = match r {
                Reply::Choice(i, t) => match label(i) {
                    Some(l) => slim_core::QuestionAnswer::option(i, fit_answer(&l)),
                    None => slim_core::QuestionAnswer::custom(fit_answer(&t)),
                },
                Reply::Text(t) => slim_core::QuestionAnswer::custom(fit_answer(&t)),
                Reply::Approve => slim_core::QuestionAnswer::custom("Yes"),
                Reply::Reject => slim_core::QuestionAnswer::custom(DECLINED),
            };
            let answer = answer.or_else(|_| slim_core::QuestionAnswer::custom(DECLINED)).ok()?;
            UiCommand::AnswerQuestion { request_id, answer }
        }
        (AskKind::Input, Reply::Choice(i, t)) => UiCommand::AnswerInput { request_id, answer: label(i).unwrap_or(t) },
        (AskKind::Input, Reply::Text(t)) if !t.trim().is_empty() => UiCommand::AnswerInput { request_id, answer: t },
        _ => UiCommand::Reject { request_id },
    };
    st.answered.insert(id.to_string(), asked);
    Some(command)
}

/// Pedido único e efêmero ao provedor (sem gravar sessão em `.slim/sessions/` nem alterar o
/// provedor ativo em `~/.slim/auth.json`). Usado para títulos, sugestão de commit e revisão.
pub struct OneshotRequest {
    pub provider: slim_core::provider::ProviderKind,
    pub model: String,
    pub cwd: PathBuf,
    pub mode: OperatingMode,
    pub prompt: String,
    pub max_output_tokens: Option<u32>,
    pub max_turns: Option<usize>,
    pub max_tool_calls: Option<usize>,
    pub timeout: Duration,
}

fn default_provider_endpoint(kind: slim_core::provider::ProviderKind) -> &'static str {
    use slim_core::provider::ProviderKind;
    match kind {
        ProviderKind::OpenAiCompatible => "https://api.openai.com/v1/chat/completions",
        ProviderKind::OpenAiCodex => slim_core::provider::CODEX_BACKEND_ENDPOINT,
        ProviderKind::Anthropic => "https://api.anthropic.com/v1/messages",
        ProviderKind::OpenCodeGo => slim_core::provider::OPENCODE_GO_BASE_URL,
        ProviderKind::OpenCodeZen => slim_core::provider::OPENCODE_ZEN_BASE_URL,
        ProviderKind::ClinePass => slim_core::provider::CLINEPASS_BASE_URL,
        ProviderKind::CommandCode => slim_core::provider::COMMANDCODE_BASE_URL,
        ProviderKind::Xai => slim_core::provider::XAI_BASE_URL,
        ProviderKind::OpenDesign => slim_core::provider::OPEN_DESIGN_BASE_URL,
        ProviderKind::Devin => slim_core::provider::DEVIN_DEFAULT_BASE_URL,
    }
}

fn format_provider_error(e: slim_core::ProviderError) -> String {
    use slim_core::ProviderError;
    match e {
        ProviderError::Cancelled => "Cancelado.".into(),
        ProviderError::Transport { message, .. } => format!("Falha de conexão: {message}"),
        ProviderError::MalformedToolCall => "Resposta inválida de ferramenta do provedor.".into(),
        ProviderError::Remote { message }
        | ProviderError::TransientRemote { message }
        | ProviderError::Api { message, .. }
        | ProviderError::InvalidResponse { message } => message,
        ProviderError::Http { status, message, .. } => format!("Erro HTTP {status}: {message}"),
    }
}

/// Executa um pedido único sem sessão persistida, usando a credencial do provedor escolhido sem
/// tocar no provedor ativo global.
pub fn run_oneshot(req: OneshotRequest, cancel: slim_core::runtime::CancellationToken) -> Result<String, String> {
    let auth = slim_cli::resolve_fast_provider_auth(req.provider)?;
    let endpoint = default_provider_endpoint(req.provider).into();

    if req.max_turns == Some(1) && req.max_tool_calls == Some(0) {
        return slim_cli::run_fast_micro_completion(
            slim_cli::FastMicroRequest {
                provider: req.provider,
                endpoint,
                model: req.model,
                api_key: auth.api_key,
                account_id: auth.account_id,
                oauth: auth.oauth,
                system_prompt: None,
                prompt: req.prompt,
                max_output_tokens: req.max_output_tokens.unwrap_or(256),
                timeout: req.timeout,
            },
            cancel,
        )
        .map_err(format_provider_error);
    }

    let provider_req = slim_cli::ProviderRequest {
        prompt: req.prompt,
        mode: req.mode,
        kind: req.provider,
        endpoint,
        model: req.model,
        api_key: auth.api_key,
        account_id: auth.account_id,
        timeout: req.timeout,
    };

    let mut options = slim_cli::ProviderRunOptions::default()
        .with_workspace_root(req.cwd)
        .with_artifact_root(std::env::temp_dir().join("slim-desktop-oneshot-artifacts"))
        .with_thinking_display(slim_core::provider::ThinkingDisplay::Omitted)
        .with_adaptive_reasoning(true);
    options.cancellation = Some(cancel);
    if req.timeout.as_secs() > 0 {
        options = options.with_time_budget_secs(req.timeout.as_secs());
    }
    if let Some(tokens) = req.max_output_tokens {
        options = options.with_max_output_tokens(tokens);
    }
    if let Some(turns) = req.max_turns {
        options = options.with_max_turns(turns);
    }
    if let Some(calls) = req.max_tool_calls {
        options = options
            .with_max_tool_calls(calls)
            .with_max_read_tool_calls(calls)
            .with_max_total_tool_calls(calls);
    }

    let result = slim_cli::run_provider_headless_with_options(provider_req, options).map_err(format_provider_error)?;
    if result.stop == "cancelled" {
        return Err("Cancelado.".into());
    }
    if result.stop == "provider_error" {
        let msg = result.stop_message.filter(|m| !m.trim().is_empty()).unwrap_or(result.text);
        return Err(if msg.trim().is_empty() { "Falha ao consultar o provedor.".into() } else { msg });
    }
    Ok(result.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slim_tui::api::{SessionId, ToolBatchId, ToolCallId};

    fn req(resume: Option<&str>, autonomy: Autonomy, model: &str, prompt: &str) -> RunRequest {
        RunRequest {
            kind: AgentKind::Slim,
            cwd: PathBuf::from("/proj"),
            prompt: prompt.into(),
            resume: resume.map(String::from),
            model: model.into(),
            effort: String::new(),
            autonomy,
            swarm: None,
            provider: String::new(),
            show_thinking: true,
        }
    }

    fn feed(events: Vec<UiEvent>) -> (State, Vec<AgentEvent>) {
        let (mut st, mut out) = (State::default(), Vec::new());
        for ev in events {
            project(ev, &mut st, &mut out);
        }
        (st, out)
    }

    fn tool(id: &str) -> (ToolBatchId, ToolCallId) {
        (ToolBatchId("b".into()), ToolCallId(id.into()))
    }

    fn no_beats(out: Vec<AgentEvent>) -> Vec<AgentEvent> {
        out.into_iter().filter(|e| *e != AgentEvent::Beat).collect()
    }

    #[test]
    fn args_cover_mode_model_and_resume() {
        assert_eq!(build_args(&req(None, Autonomy::Edit, " ", "oi"), None).unwrap(), ["--prompt", "oi", "--thinking-display", "summarized"]);
        assert_eq!(build_args(&req(None, Autonomy::Full, "", "--plan"), None).unwrap(), ["--prompt", "--plan", "--thinking-display", "summarized"]);
        assert_eq!(
            build_args(&req(Some("tui-1-2-3"), Autonomy::ReadOnly, "sol", "x"), None).unwrap(),
            ["--prompt", "x", "--read-only", "--model", "sol", "--thinking-display", "summarized", "--resume", "/proj/.slim/sessions/tui-1-2-3.jsonl"]
        );
        // O modo Plan e o provedor da conversa (não o que estiver ativo quando o motor abrir).
        let mut r = req(None, Autonomy::Plan, "", "y");
        r.provider = " anthropic ".into();
        assert_eq!(build_args(&r, None).unwrap(), ["--prompt", "y", "--plan", "--thinking-display", "summarized", "--provider", "anthropic"]);
        // Aberto sem mensagem (um /compact ou um "!" sem motor): sem --prompt; retomando, com um vazio.
        assert_eq!(build_args(&req(None, Autonomy::Full, "", ""), None).unwrap(), ["--thinking-display", "summarized"]);
        assert_eq!(build_args(&req(Some("s1"), Autonomy::Full, "", ""), None).unwrap(), ["--prompt", "", "--thinking-display", "summarized", "--resume", "/proj/.slim/sessions/s1.jsonl"]);
        // O raciocínio escondido troca o valor, não o resto.
        let mut quiet = req(None, Autonomy::Full, "", "oi");
        quiet.show_thinking = false;
        assert_eq!(build_args(&quiet, None).unwrap(), ["--prompt", "oi", "--thinking-display", "omitted"]);
    }

    #[test]
    fn each_autonomy_maps_to_a_slim_mode_and_a_swarm_member_stays_in_auto() {
        assert_eq!(mode_of(&req(None, Autonomy::ReadOnly, "", "")), OperatingMode::ReadOnly);
        assert_eq!(mode_of(&req(None, Autonomy::Plan, "", "")), OperatingMode::Plan);
        assert_eq!(mode_of(&req(None, Autonomy::Edit, "", "")), OperatingMode::Auto);
        assert_eq!(mode_of(&req(None, Autonomy::Full, "", "")), OperatingMode::Auto);
        assert_eq!(mode_of(&req(None, Autonomy::Code, "", "")), OperatingMode::Code);
        let mut r = req(None, Autonomy::Plan, "", "");
        r.swarm = Some(board("/a", &[]));
        assert_eq!(mode_of(&r), OperatingMode::Plan);
        // No modo Código em swarm, roda no automático (sem acesso ao shell irrestrito).
        r.autonomy = Autonomy::Code;
        assert_eq!(mode_of(&r), OperatingMode::Auto);
        assert_eq!(engine_mode(Autonomy::Code, false), OperatingMode::Code);
        assert_eq!(engine_mode(Autonomy::Code, true), OperatingMode::Auto);
        assert_eq!(engine_mode(Autonomy::Plan, true), OperatingMode::Plan);
        assert_eq!(engine_mode(Autonomy::ReadOnly, true), OperatingMode::ReadOnly);
    }

    #[test]
    fn code_mode_opens_the_engine_with_the_code_flag() {
        let args = build_args(&req(None, Autonomy::Code, "", "oi"), None).unwrap();
        assert_eq!(args, ["--prompt", "oi", "--code", "--thinking-display", "summarized"]);
        // O agente do swarm não recebe a regra de só leitura nem de plano no modo Código.
        let mut r = req(None, Autonomy::Code, "", "tarefa");
        r.swarm = Some(board("/a", &["--swarm-mcp", "/d", "backend"]));
        assert!(!prompt_text(&r).contains(SWARM_READ_ONLY) && !prompt_text(&r).contains(SWARM_PLAN));
        assert!(!build_args(&r, None).unwrap().contains(&"--code".to_string()), "swarm fica no automático");
    }

    #[test]
    fn each_call_of_a_code_program_becomes_a_step_with_output_diff_and_end() {
        let (b, prog) = tool("code-1");
        let step = ToolCallId("code-1:1".into());
        let edit = ToolCallId("code-1:2".into());
        let diff = slim_core::ToolEditDiff { path: "src/a.rs".into(), hunks: vec![slim_core::ToolEditHunk { start_line: 3, removed: vec!["a".into()], added: vec!["b".into()] }], truncated: false };
        let (_, out) = feed(vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: prog.clone(), name: "codemode".into(), arguments_summary: "const files = await slim.list({});…".into() },
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: step.clone(), name: "read".into(), arguments_summary: "path=src/a.rs".into() },
            UiEvent::ToolStepEnded { batch_id: b.clone(), call_id: step, name: "read".into(), success: true, duration_ms: 3, output: "fn main() {}".into(), diff: None },
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: edit.clone(), name: "patch".into(), arguments_summary: "path=src/a.rs · +1 -1".into() },
            UiEvent::ToolStepEnded { batch_id: b.clone(), call_id: edit, name: "patch".into(), success: false, duration_ms: 2, output: "match count 0".into(), diff: Some(diff) },
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: prog.clone(), name: "codemode".into(), output: "{\"ok\":true}".into(), content_handle: None },
            UiEvent::ToolEnded { batch_id: b, call_id: prog, name: "codemode".into(), success: true, duration_ms: 9 },
        ]);
        let steps: Vec<_> = out.iter().filter(|e| !matches!(e, AgentEvent::Beat)).cloned().collect();
        assert_eq!(steps[0], AgentEvent::ToolStart { id: "code-1".into(), name: "codemode".into(), input: "const files = await slim.list({});…".into() }, "o programa fica com a primeira instrução");
        assert_eq!(steps[1], AgentEvent::ToolStart { id: "code-1:1".into(), name: "read".into(), input: r#"{"path":"src/a.rs"}"#.into() });
        assert_eq!(steps[2], AgentEvent::ToolEnd { id: "code-1:1".into(), output: "fn main() {}".into(), is_error: false });
        assert!(matches!(&steps[3], AgentEvent::ToolStart { id, name, .. } if id == "code-1:2" && name == "patch"));
        let AgentEvent::ToolInput { id, input } = &steps[4] else { panic!("{steps:?}") };
        assert_eq!(id, "code-1:2");
        assert!(input.contains("+b"), "o diff da edição abre no passo: {input}");
        assert_eq!(steps[5], AgentEvent::ToolEnd { id: "code-1:2".into(), output: "match count 0".into(), is_error: true });
        assert_eq!(steps[6], AgentEvent::ToolEnd { id: "code-1".into(), output: "{\"ok\":true}".into(), is_error: false });
        assert_eq!(steps.len(), 7, "{steps:?}");
    }

    #[test]
    fn the_engine_key_ignores_the_mode_and_the_prompt() {
        let a = req(Some("s"), Autonomy::ReadOnly, "sol", "um");
        let mut b = req(None, Autonomy::Full, " sol ", "dois");
        assert_eq!(EngineKey::of(&a), EngineKey::of(&b), "o modo troca no motor vivo");
        b.effort = "high".into();
        assert_ne!(EngineKey::of(&a), EngineKey::of(&b));
        b.effort = "high; rm".into();
        assert_eq!(EngineKey::of(&a), EngineKey::of(&b), "esforço que o Slim não aceita é o padrão");
        b.show_thinking = false;
        assert_ne!(EngineKey::of(&a), EngineKey::of(&b), "mostrar o raciocínio separa motores");
        b.show_thinking = true;
        b.provider = "anthropic".into();
        assert_ne!(EngineKey::of(&a), EngineKey::of(&b));
        let mut c = req(None, Autonomy::Full, "sol", "x");
        c.swarm = Some(board("/a", &[]));
        assert_ne!(EngineKey::of(&a), EngineKey::of(&c), "o quadro do swarm faz parte do motor");
    }

    #[test]
    fn session_id_cannot_leave_the_sessions_folder() {
        for bad in ["", "../x", "a/b", "a.b", "a b"] {
            assert!(session_path(Path::new("/proj"), bad).is_none(), "{bad:?}");
            assert!(build_args(&req(Some(bad), Autonomy::Edit, "", "x"), None).is_err(), "{bad:?}");
        }
    }

    fn board(command: &str, args: &[&str]) -> SwarmRun {
        SwarmRun { server: "slim_swarm".into(), command: command.into(), args: args.iter().map(|a| a.to_string()).collect(), system_prompt: "You are the coordinator.".into() }
    }

    #[test]
    fn a_swarm_member_gets_the_board_and_its_role_in_the_first_message() {
        let mut r = req(None, Autonomy::Full, "", "Board: #3 calls you.");
        r.swarm = Some(board("/apps/Slim Desktop", &["--swarm-mcp", "/d", "backend"]));
        let args = build_args(&r, Some(Path::new("/tmp/q.toml"))).unwrap();
        assert_eq!(args, ["--prompt", "You are the coordinator.\n\n---\n\nBoard: #3 calls you.", "--thinking-display", "summarized", "--mcp-config", "/tmp/q.toml"]);
        // Na conversa retomada o papel já está lá.
        r.resume = Some("tui-1".into());
        assert_eq!(prompt_text(&r), "Board: #3 calls you.");
        // No motor nativo Slim, `ReadOnly` e `Plan` preservam o OperatingMode real com allowlist MCP
        // e sem injetar regra extra que muda o prefixo de prompt; Legacy continua usando a regra em texto.
        r.autonomy = Autonomy::ReadOnly;
        let args = build_args(&r, Some(Path::new("/tmp/q.toml"))).unwrap();
        assert!(args.contains(&"--read-only".to_string()), "{args:?}");
        assert_eq!(mode_of(&r), OperatingMode::ReadOnly);
        assert_eq!(args[1], "Board: #3 calls you.");
        r.kind = AgentKind::Legacy;
        assert_eq!(prompt_text(&r), format!("{SWARM_READ_ONLY}\n\nBoard: #3 calls you."));
        r.kind = AgentKind::Slim;
        r.resume = None;
        assert!(prompt_text(&r).starts_with("You are the coordinator.\n\n---\n\nBoard: #3"));
        r.resume = Some("tui-1".into());
        r.autonomy = Autonomy::Plan;
        assert_eq!(mode_of(&r), OperatingMode::Plan);
        assert_eq!(prompt_text(&r), "Board: #3 calls you.");
        r.kind = AgentKind::Legacy;
        assert_eq!(prompt_text(&r), format!("{SWARM_PLAN}\n\nBoard: #3 calls you."));
        r.kind = AgentKind::Slim;
        r.autonomy = Autonomy::Edit;
        assert_eq!(prompt_text(&r), "Board: #3 calls you.");
        assert_eq!(engine_mode(Autonomy::Plan, false), OperatingMode::Plan);
        assert_eq!(engine_mode(Autonomy::ReadOnly, false), OperatingMode::ReadOnly);
        // Fora do swarm nada muda no texto.
        assert_eq!(prompt_text(&req(None, Autonomy::ReadOnly, "", "oi")), "oi");
    }

    #[test]
    fn context_telemetry_computes_weighted_tokens_and_promotes_keep_alive_on_ttl_drift() {
        let t = ContextTelemetry {
            uncached_input_tokens: 1_000,
            cache_write_tokens: 4_000,
            cache_read_tokens: 100_000,
            output_tokens: 500,
            ..ContextTelemetry::default()
        };
        assert_eq!(t.weighted_tokens(), 1_000 + 5_000 + 10_000 + 2_000);
        assert_eq!(t.cache_hit_pct(), Some(95));

        let dir = std::env::temp_dir().join(format!("slim-drift-promo-{}", std::process::id()));
        update_live_context(
            &dir,
            Some("sess-drift"),
            vec![ContextUpdate::Drift(CacheDriftInfo {
                hit_ratio_pct: 12,
                input_tokens: 40_000,
                cache_read_tokens: 4_800,
                cause: "provider_eviction_or_ttl_expired".into(),
            })],
        );
        let snap = context_telemetry_snapshot(&dir, "sess-drift").unwrap();
        assert_eq!(snap.drift_count, 1);
        assert!(lock(&KEEP_ALIVE_PROMOTED).as_ref().is_some_and(|s| s.contains(&(dir.clone(), "sess-drift".to_string()))));
        let _ = lock(&LIVE_CONTEXT).as_mut().map(|m| m.remove(&(dir.clone(), "sess-drift".to_string())));
        let _ = lock(&KEEP_ALIVE_PROMOTED).as_mut().map(|s| s.remove(&(dir, "sess-drift".to_string())));
    }

    #[test]
    fn the_board_config_is_toml_with_every_value_quoted_and_goes_away_with_the_engine() {
        let sw = board("/apps/a \"b\"\\c", &["--swarm-mcp", "/d/x y", "back\nend"]);
        assert_eq!(
            mcp_toml(&sw),
            "[mcp.servers.\"slim_swarm\"]\ncommand = \"/apps/a \\\"b\\\"\\\\c\"\nargs = [\"--swarm-mcp\", \"/d/x y\", \"back\\nend\"]\nexposure = \"direct\"\ndescription = \"The shared board of this Slim Desktop swarm\"\n"
        );
        let (a, b) = (McpFile::write(&sw).unwrap(), McpFile::write(&sw).unwrap());
        assert_ne!(a.0, b.0, "cada motor tem o seu arquivo");
        assert_eq!(std::fs::read_to_string(&a.0).unwrap(), mcp_toml(&sw));
        let path = a.0.clone();
        drop(a);
        assert!(!path.exists() && b.0.exists());
    }

    #[test]
    fn the_tokens_of_each_request_add_up_in_the_done_line() {
        let (st, out) = feed(vec![
            UiEvent::run_started(1),
            UiEvent::UsagePartial { input_tokens: 12_000, output_tokens: 0 },
            UiEvent::Usage { input_tokens: 345, output_tokens: 678 },
            UiEvent::Usage { input_tokens: 1_000, output_tokens: 1_000 },
            UiEvent::RunCompleted { run_id: 1 },
        ]);
        assert_eq!(st.tokens, (13_345, 1_678));
        assert_eq!(out.last(), Some(&AgentEvent::Done { summary: "13.345 tokens de entrada, 1.678 de saída".into(), is_error: false }));
        let (_, out) = feed(vec![UiEvent::run_started(1), UiEvent::RunCompleted { run_id: 1 }]);
        assert_eq!(out.last(), Some(&AgentEvent::Done { summary: String::new(), is_error: false }), "sem uso informado, sem número");
    }

    #[test]
    fn a_run_becomes_session_text_tools_and_done() {
        let (b, c) = tool("t1");
        let (st, out) = feed(vec![
            UiEvent::SessionSnapshot { session_id: SessionId("tui-9".into()), cwd: "/proj".into(), skill_names: vec![] },
            UiEvent::run_started(1),
            UiEvent::ThinkingDelta { text: "hm".into() },
            UiEvent::AssistantDelta { text: "Vou ".into() },
            UiEvent::AssistantDelta { text: "ler.".into() },
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "read".into(), arguments_summary: "a.txt".into() },
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "read".into(), output: "x".repeat(MAX_TOOL_OUTPUT + 10), content_handle: None },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "read".into(), success: false, duration_ms: 3 },
            UiEvent::RunCompleted { run_id: 1 },
        ]);
        assert_eq!(st.end, Some(End::Completed));
        assert_eq!(st.session.as_deref(), Some("tui-9"), "o motor se registra com a sessão");
        assert!(st.outputs.is_empty());
        let out = no_beats(out);
        assert_eq!(out[0], AgentEvent::SessionId("tui-9".into()));
        assert_eq!(out[1], AgentEvent::ThinkingDelta("hm".into()));
        assert_eq!(out[2..4], [AgentEvent::TextDelta("Vou ".into()), AgentEvent::TextDelta("ler.".into())]);
        assert_eq!(out[4], AgentEvent::ToolStart { id: "t1".into(), name: "read".into(), input: "a.txt".into() });
        match &out[5] {
            AgentEvent::ToolEnd { id, output, is_error } => {
                assert!(id == "t1" && *is_error);
                assert!(output.contains("caracteres omitidos") && output.len() < MAX_TOOL_OUTPUT + 60);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(out[6], AgentEvent::Done { summary: String::new(), is_error: false });
    }

    fn page(n: u64, text: &str, next: Option<u64>) -> UiEvent {
        UiEvent::ContentPageLoaded { handle: ContentHandle("h".into()), request_id: ContentRequestId(n), cursor: None, text: text.into(), next_cursor: next.map(PageCursor) }
    }

    #[test]
    fn the_whole_tool_output_comes_in_pages_before_the_step_ends() {
        let (b, c) = tool("t1");
        let (mut st, mut out) = (State::default(), Vec::new());
        for ev in [
            UiEvent::run_started(1),
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), arguments_summary: "command=cargo test · limit 600s".into() },
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), output: "exit 101".into(), content_handle: Some(ContentHandle("h".into())) },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "shell".into(), success: false, duration_ms: 3 },
            UiEvent::RunCompleted { run_id: 1 },
        ] {
            project(ev, &mut st, &mut out);
        }
        // Pediu head/tail direto em uma chamada só; o fim da ferramenta e o da execução esperam por ela.
        assert!(matches!(st.cmds.as_slice(), [UiCommand::RequestContentHeadTail { request_id: ContentRequestId(1), max_bytes: MAX_TOOL_OUTPUT, .. }]), "{:?}", st.cmds);
        assert!(st.end.is_none() && st.deferred.is_some());
        assert!(!out.iter().any(|e| matches!(e, AgentEvent::ToolEnd { .. } | AgentEvent::Done { .. })));
        assert_eq!(out.iter().find(|e| matches!(e, AgentEvent::ToolStart { .. })), Some(&AgentEvent::ToolStart { id: "t1".into(), name: "shell".into(), input: r#"{"command":"cargo test"}"#.into() }));
        st.cmds.clear();
        // Página do meio: pede a próxima, com o cursor que o Slim deu.
        project(page(1, "exit 101\nstdout:\n", Some(18)), &mut st, &mut out);
        assert!(matches!(st.cmds.as_slice(), [UiCommand::RequestContentPage { request_id: ContentRequestId(2), cursor: Some(PageCursor(18)), .. }]));
        // Página que não é desta conversa: ignorada.
        project(page(99, "lixo", None), &mut st, &mut out);
        project(page(2, "error[E0308]: mismatched types", None), &mut st, &mut out);
        let out = no_beats(out);
        let tail = &out[out.len() - 2..];
        assert_eq!(tail[0], AgentEvent::ToolEnd { id: "t1".into(), output: "exit 101\nstdout:\nerror[E0308]: mismatched types".into(), is_error: true });
        assert!(matches!(tail[1], AgentEvent::Done { .. }));
        assert_eq!(st.end, Some(End::Completed));
    }

    /// Saída bem maior que o que se mostra: as páginas são lidas até a última, e o que fica é o
    /// começo e o fim de verdade (não o fim das primeiras páginas), com a conta certa do que saiu.
    #[test]
    fn a_long_tool_output_keeps_its_real_end() {
        let (b, c) = tool("t1");
        let (mut st, mut out) = (State::default(), Vec::new());
        for ev in [
            UiEvent::run_started(1),
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), arguments_summary: "command=cargo test · limit 600s".into() },
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), output: "exit 101".into(), content_handle: Some(ContentHandle("h".into())) },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "shell".into(), success: false, duration_ms: 3 },
        ] {
            project(ev, &mut st, &mut out);
        }
        // 40 páginas de 16 KiB (640 KiB): dez vezes o teto antigo de leitura.
        let (pages, size) = (40u64, 16 * 1024);
        for n in 1..=pages {
            let last = n == pages;
            let mut text = format!("página {n:02} ").repeat(size / 11);
            if n == 1 {
                text.insert_str(0, "COMEÇO ");
            }
            if last {
                text.push_str("error[E0308]: o erro está no fim");
            }
            st.cmds.clear();
            project(page(n, &text, (!last).then_some(n * size as u64)), &mut st, &mut out);
            assert_eq!(st.cmds.len(), usize::from(!last), "página {n}: pede a seguinte até a última");
        }
        let out = no_beats(out);
        match out.last() {
            Some(AgentEvent::ToolEnd { id, output, is_error }) => {
                assert!(id == "t1" && *is_error);
                assert!(output.starts_with("COMEÇO página 01"), "{}", &output[..40]);
                assert!(output.ends_with("error[E0308]: o erro está no fim"), "o fim é o da saída inteira");
                assert!(output.contains("página 40") && !output.contains("página 04"), "o meio sai, não o fim");
                assert!(output.contains("caracteres omitidos") && output.len() < MAX_TOOL_OUTPUT + 60);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_page_keeps_the_preview_and_a_late_page_does_not_hold_the_end() {
        let (b, c) = tool("t1");
        let start = |st: &mut State, out: &mut Vec<AgentEvent>| {
            for ev in [
                UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "read".into(), arguments_summary: "path=a.rs".into() },
                UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "read".into(), output: "primeira linha".into(), content_handle: Some(ContentHandle("h".into())) },
                UiEvent::ToolEnded { batch_id: b.clone(), call_id: c.clone(), name: "read".into(), success: true, duration_ms: 3 },
            ] {
                project(ev, st, out);
            }
        };
        let (mut st, mut out) = (State::default(), Vec::new());
        start(&mut st, &mut out);
        project(UiEvent::ContentPageFailed { handle: ContentHandle("h".into()), request_id: ContentRequestId(1), cursor: None, message: "no longer retained".into() }, &mut st, &mut out);
        assert!(out.contains(&AgentEvent::ToolEnd { id: "t1".into(), output: "primeira linha".into(), is_error: false }));
        // Sem resposta a tempo: o fim sai com a prévia e a execução acaba.
        let (mut st, mut out) = (State::default(), Vec::new());
        start(&mut st, &mut out);
        project(UiEvent::RunCompleted { run_id: 1 }, &mut st, &mut out);
        assert!(st.end.is_none());
        flush_pages(&mut st, &mut out);
        assert!(out.contains(&AgentEvent::ToolEnd { id: "t1".into(), output: "primeira linha".into(), is_error: false }));
        assert_eq!(st.end, Some(End::Completed));
        project(page(1, "tarde demais", None), &mut st, &mut out);
        assert_eq!(out.iter().filter(|e| matches!(e, AgentEvent::ToolEnd { .. })).count(), 1);
    }

    #[test]
    fn a_long_output_keeps_its_beginning_and_its_end() {
        let mut p = Page::default();
        p.push(&"a".repeat(15_000));
        p.push(&"b".repeat(30_000));
        p.push("ERRO NO FIM");
        let text = p.text();
        assert!(text.starts_with(&"a".repeat(MAX_TOOL_OUTPUT / 2)) && text.ends_with("ERRO NO FIM"), "{}", &text[..40]);
        assert!(text.contains("(25011 caracteres omitidos)"), "{}", &text[9_990..10_060]);
        assert!(text.len() < MAX_TOOL_OUTPUT + 60);
        // Curto: vem inteiro, sem marca.
        let mut p = Page::default();
        p.push("ok\n");
        p.push("fim");
        assert_eq!(p.text(), "ok\nfim");
        // Corte em letra de mais de um byte não quebra o texto.
        assert!(clip_ends(&"é".repeat(MAX_TOOL_OUTPUT), MAX_TOOL_OUTPUT).contains("caracteres omitidos"));
    }

    #[test]
    fn the_tool_summary_becomes_the_input_the_conversation_reads() {
        let (input, stats) = tool_input("patch", "path=src/a.rs · +3 -1");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&input).unwrap(), serde_json::json!({"path": "src/a.rs", "added": 3, "removed": 1}));
        assert_eq!(stats, Some((3, 1)));
        assert_eq!(tool_input("shell", "command=ls -la · limit 600s").0, r#"{"command":"ls -la"}"#);
        assert_eq!(tool_input("shell", "program=cargo \"test\" · limit 1s").0, r#"{"command":"cargo \"test\""}"#);
        assert_eq!(tool_input("read", "path=a=b.rs").0, r#"{"path":"a=b.rs"}"#);
        assert_eq!(tool_input("search", "query=fn main").0, r#"{"query":"fn main"}"#);
        assert_eq!(tool_input("list", "glob=*.rs").0, r#"{"pattern":"*.rs"}"#);
        // Fora do shell, " · limit" é parte do valor; o que não se reconhece fica como veio.
        assert_eq!(tool_input("read", "path=x · limit 3").0, r#"{"path":"x · limit 3"}"#);
        assert_eq!(tool_input("mcp", "slim_swarm.board_post"), ("slim_swarm.board_post".to_string(), None));
        assert_eq!(tool_input("x", "name=abc").0, "name=abc");
        assert_eq!(tool_input("x", "").0, "");
        assert_eq!(tool_input("patch", "path=a · +x -1").0, r#"{"path":"a · +x -1"}"#, "números que não são números");
    }

    #[test]
    fn a_patch_diff_updates_the_step_input() {
        let (b, c) = tool("p1");
        let diff = slim_core::ToolEditDiff { path: "src/a.rs".into(), hunks: vec![slim_core::ToolEditHunk { start_line: 12, removed: vec!["old".into()], added: vec!["new".into(), "more".into()] }], truncated: false };
        let (_, out) = feed(vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "patch".into(), arguments_summary: "path=src/a.rs · +5 -1".into() },
            UiEvent::ToolDiff { batch_id: b, call_id: c, diff: diff.clone() },
        ]);
        let AgentEvent::ToolInput { id, input } = &out[1] else { panic!("{out:?}") };
        let v: serde_json::Value = serde_json::from_str(input).unwrap();
        assert_eq!(id, "p1");
        assert_eq!((v["path"].as_str(), v["added"].as_u64(), v["removed"].as_u64()), (Some("src/a.rs"), Some(5), Some(1)), "as contas do resumo valem mesmo com o diff cortado");
        assert_eq!(v["patch"], "@@ -12,1 +12,2 @@\n-old\n+new\n+more\n");
        // Sem resumo: as contas vêm do próprio diff.
        let v: serde_json::Value = serde_json::from_str(&diff_input(&diff, None)).unwrap();
        assert_eq!((v["added"].as_u64(), v["removed"].as_u64()), (Some(2), Some(1)));
        // Diff cortado pelo Slim: o cartão diz que faltam linhas, e o aviso não conta como linha.
        let cut = slim_core::ToolEditDiff { truncated: true, ..diff };
        let v: serde_json::Value = serde_json::from_str(&diff_input(&cut, None)).unwrap();
        assert_eq!(v["patch"], "@@ -12,1 +12,2 @@\n-old\n+new\n+more\n@@ diff cortado: linhas omitidas @@\n");
        assert_eq!((v["added"].as_u64(), v["removed"].as_u64()), (Some(2), Some(1)));
    }

    fn todos(items: &[(&str, slim_tui::api::TodoItemStatus)]) -> UiEvent {
        UiEvent::TodoChanged {
            items: items.iter().enumerate().map(|(i, (t, s))| slim_tui::api::TodoItemView { reason: None, id: Some(i as u64 + 1), title: (*t).into(), status: *s }).collect(),
        }
    }

    #[test]
    fn the_slim_todo_list_becomes_one_todo_write_step() {
        use slim_tui::api::TodoItemStatus::*;
        let (b, c) = tool("t1");
        let list = todos(&[("ler", Completed), ("editar", InProgress), ("testar", Blocked), ("x", Cancelled)]);
        let (st, out) = feed(vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "todo".into(), arguments_summary: "editar".into() },
            list.clone(),
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "todo".into(), output: "todo 2 [in_progress]: editar".into(), content_handle: None },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "todo".into(), success: true, duration_ms: 1 },
            list.clone(),
            todos(&[]),
        ]);
        assert!(st.todo_calls.is_empty() && st.outputs.is_empty());
        let json = r#"{"todos":[{"content":"ler","status":"completed"},{"content":"editar","status":"in_progress"},{"content":"testar","status":"pending"},{"content":"x","status":"cancelled"}]}"#;
        assert_eq!(
            no_beats(out),
            [
                AgentEvent::ToolStart { id: "slim-todo-1".into(), name: "todo_write".into(), input: json.into() },
                AgentEvent::ToolEnd { id: "slim-todo-1".into(), output: String::new(), is_error: false },
            ],
            "a `todo` nativa some; a repetição e a lista vazia não geram passo"
        );
        // Uma lista nova vira outro passo, com id próprio.
        let (mut st, mut out) = (st, Vec::new());
        project(todos(&[("ler", Completed), ("editar", Completed)]), &mut st, &mut out);
        assert!(matches!(&out[0], AgentEvent::ToolStart { id, name, .. } if id == "slim-todo-2" && name == "todo_write"));
        // A mensagem seguinte no mesmo motor lembra da lista: a mesma não volta como passo novo.
        let mut host_memory = Memory::default();
        host_memory.last_todos = st.last_todos.clone();
        host_memory.todo_steps = st.todo_steps;
        let mut next = State { last_todos: host_memory.last_todos, todo_steps: host_memory.todo_steps, ..State::default() };
        let mut out = Vec::new();
        project(todos(&[("ler", Completed), ("editar", Completed)]), &mut next, &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn a_failed_slim_todo_call_stays_visible() {
        let (b, c) = tool("t2");
        let (st, out) = feed(vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "todo".into(), arguments_summary: "x".into() },
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "todo".into(), output: "invalid todo arguments".into(), content_handle: None },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "todo".into(), success: false, duration_ms: 1 },
        ]);
        assert!(st.todo_calls.is_empty() && st.outputs.is_empty());
        assert_eq!(
            no_beats(out),
            [
                AgentEvent::ToolStart { id: "t2".into(), name: "todo".into(), input: "x".into() },
                AgentEvent::ToolEnd { id: "t2".into(), output: "invalid todo arguments".into(), is_error: true },
            ]
        );
    }

    #[test]
    fn failures_stops_and_cancel_end_the_run() {
        let (st, out) = feed(vec![UiEvent::run_started(1), UiEvent::RunFailed { run_id: Some(1), message: "401".into() }]);
        assert_eq!(st.end, Some(End::Failed));
        assert!(out.contains(&AgentEvent::Error("401".into())));
        let (st, out) = feed(vec![UiEvent::RunStopped { run_id: 1, message: "limite de turnos".into() }]);
        assert_eq!(st.end, Some(End::Failed));
        assert!(matches!(&out[0], AgentEvent::Error(m) if m.contains("limite de turnos")));
        let (st, out) = feed(vec![UiEvent::run_started(1), UiEvent::RunCancelled { run_id: 1 }]);
        assert_eq!(st.end, Some(End::Cancelled));
        assert_eq!(out, [AgentEvent::Beat]);
        let (st, _) = feed(vec![UiEvent::FatalError { run_id: None, message: "x".into() }]);
        assert!(st.dead && st.end == Some(End::Failed), "erro fatal fecha o motor");
    }

    #[test]
    fn a_refused_prompt_fails_with_the_reason_that_follows() {
        let (st, out) = feed(vec![
            UiEvent::Notification { message: "aviso comum".into() },
            UiEvent::RestoreDraft { text: "oi".into() },
            UiEvent::Notification { message: "Use /revisar TAREFA".into() },
        ]);
        assert_eq!(st.end, Some(End::Failed));
        assert_eq!(out, [AgentEvent::Raw("aviso comum".into()), AgentEvent::Error("Use /revisar TAREFA".into())]);
        // Sem login do provedor: o motivo em português, e o motor não serve mais para mensagens.
        let (st, out) = feed(vec![UiEvent::RestoreDraft { text: "oi".into() }, UiEvent::Notification { message: NO_PROVIDER.into() }]);
        assert!(st.end == Some(End::Failed) && st.no_provider);
        assert_eq!(out, [AgentEvent::Error(NO_PROVIDER_PT.into())]);
        let (st, out) = feed_into(State { admission: Some(admission(3)), ..State::default() }, vec![UiEvent::PromptPreparationFailed { admission: admission(3), message: NO_PROVIDER.into() }]);
        assert!(st.end == Some(End::Failed) && st.no_provider && out == [AgentEvent::Error(NO_PROVIDER_PT.into())]);
        let (st, out) = feed_into(State { compact: true, ..State::default() }, vec![UiEvent::Notification { message: NO_PROVIDER.into() }]);
        assert!(st.end == Some(End::Failed) && st.no_provider && out == [AgentEvent::Error(NO_PROVIDER_PT.into())], "o /compact também");
        // Com a execução em curso, devolver o rascunho não é recusa.
        let (st, _) = feed(vec![UiEvent::run_started(1), UiEvent::RestoreDraft { text: "x".into() }]);
        assert!(st.refused.is_none() && st.end.is_none());
    }

    #[test]
    fn a_compact_that_does_not_run_ends_with_the_reason() {
        let mut st = State { compact: true, ..State::default() };
        let mut out = Vec::new();
        project(UiEvent::Notification { message: "Already compacted".into() }, &mut st, &mut out);
        assert_eq!(out, [AgentEvent::Raw("Already compacted".into()), AgentEvent::Done { summary: String::new(), is_error: false }]);
        assert_eq!(st.end, Some(End::Completed));
        // Rodando, o aviso é só um aviso.
        let mut st = State { compact: true, ..State::default() };
        let mut out = Vec::new();
        project(UiEvent::run_started(2), &mut st, &mut out);
        project(UiEvent::Notification { message: "x".into() }, &mut st, &mut out);
        assert!(st.end.is_none() && out.contains(&AgentEvent::Raw("x".into())));
    }

    #[test]
    fn questions_and_approvals_wait_for_the_person() {
        let id = |s: &str| InteractionRequestId(s.into());
        let opt = |l: &str, d: &str| slim_core::QuestionOption { label: l.into(), description: d.into() };
        let (mut st, out) = feed(vec![
            UiEvent::QuestionRequired { request_id: id("q1"), question: "Qual pasta?".into(), options: vec![opt("src", "o código"), opt("docs", "")], persisted: false },
            UiEvent::ApprovalRequired { request_id: id("a1"), summary: "rm -rf build".into(), persisted: false },
            UiEvent::InputRequired { request_id: id("i1"), prompt: "Nome da branch?".into(), options: vec!["main".into()], persisted: false },
        ]);
        assert!(st.end.is_none());
        assert_eq!(out[0], AgentEvent::Ask { id: "q1".into(), kind: AskKind::Question, text: "Qual pasta?".into(), options: vec!["src\no código".into(), "docs".into()] });
        assert!(matches!(&out[1], AgentEvent::Ask { kind: AskKind::Approval, text, .. } if text == "rm -rf build"));
        // Opção escolhida vai com o rótulo (sem a descrição); aprovação; texto livre.
        let q = answer(&mut st, "q1", Reply::Choice(0, String::new())).unwrap();
        assert!(matches!(&q, UiCommand::AnswerQuestion { request_id, answer } if *request_id == id("q1") && answer.answer == "src" && answer.source == slim_core::QuestionAnswerSource::Option { option_index: 0 }));
        assert_eq!(answer(&mut st, "a1", Reply::Approve), Some(UiCommand::Approve { request_id: id("a1") }));
        assert_eq!(answer(&mut st, "a1", Reply::Approve), None, "cada pedido é respondido uma vez");
        assert_eq!(answer(&mut st, "i1", Reply::Text("feat/x".into())), Some(UiCommand::AnswerInput { request_id: id("i1"), answer: "feat/x".into() }));
        // Permissão que não cabe no pedido recusa.
        let (mut st, _) = feed(vec![UiEvent::ApprovalRequired { request_id: id("a2"), summary: "x".into(), persisted: false }]);
        assert_eq!(answer(&mut st, "a2", Reply::Text("sim".into())), Some(UiCommand::Reject { request_id: id("a2") }));
    }

    fn custom_answer(cmd: Option<UiCommand>) -> String {
        match cmd {
            Some(UiCommand::AnswerQuestion { answer, .. }) => {
                assert_eq!(answer.source, slim_core::QuestionAnswerSource::Custom);
                answer.answer
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_question_is_never_rejected() {
        let id = |s: &str| InteractionRequestId(s.into());
        let question = |n: &str| UiEvent::QuestionRequired { request_id: id(n), question: "?".into(), options: vec![], persisted: false };
        let (mut st, _) = feed(vec![question("q1"), question("q2"), question("q3"), question("q4"), question("q5")]);
        // Escolha fora da lista vira resposta livre com o texto dela.
        assert_eq!(custom_answer(answer(&mut st, "q1", Reply::Choice(3, "x".into()))), "x");
        // Recusar, ou nada escrito: "não quis responder" (o agente segue em vez de travar).
        assert_eq!(custom_answer(answer(&mut st, "q2", Reply::Reject)), DECLINED);
        assert_eq!(custom_answer(answer(&mut st, "q3", Reply::Text("  ".into()))), DECLINED);
        // Longa demais: cortada no limite do Slim, numa fronteira de caractere.
        let long = "ç".repeat(slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES);
        let cut = custom_answer(answer(&mut st, "q4", Reply::Text(long)));
        assert!(cut.len() <= slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES && cut.len() > slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES - 2 && cut.chars().all(|c| c == 'ç'));
        assert_eq!(custom_answer(answer(&mut st, "q5", Reply::Text("pode".into()))), "pode");
    }

    #[test]
    fn a_refused_answer_reopens_the_question_with_the_reason() {
        let id = |s: &str| InteractionRequestId(s.into());
        let (mut st, _) = feed(vec![UiEvent::QuestionRequired { request_id: id("q1"), question: "Qual?".into(), options: vec![], persisted: false }]);
        answer(&mut st, "q1", Reply::Text("a".into())).unwrap();
        let mut out = Vec::new();
        project(UiEvent::InteractionAcknowledged { request_id: id("q1"), accepted: false, message: "question does not belong to the active run".into() }, &mut st, &mut out);
        assert_eq!(out[0], AgentEvent::Raw("O Slim não aceitou a resposta: question does not belong to the active run".into()));
        assert_eq!(out[1], AgentEvent::Ask { id: "q1".into(), kind: AskKind::Question, text: "Qual?".into(), options: vec![] });
        assert!(answer(&mut st, "q1", Reply::Text("b".into())).is_some(), "dá para responder de novo");
        // Confirmada: não reabre mais nada.
        let mut out = Vec::new();
        project(UiEvent::InteractionAcknowledged { request_id: id("q1"), accepted: true, message: String::new() }, &mut st, &mut out);
        assert!(out.is_empty() && st.answered.is_empty());
        // Permissão recusada pelo Slim: só o motivo (não há como responder de outro jeito).
        let (mut st, _) = feed(vec![UiEvent::ApprovalRequired { request_id: id("a1"), summary: "x".into(), persisted: false }]);
        answer(&mut st, "a1", Reply::Approve).unwrap();
        let mut out = Vec::new();
        project(UiEvent::InteractionAcknowledged { request_id: id("a1"), accepted: false, message: "route unavailable".into() }, &mut st, &mut out);
        assert_eq!(out.len(), 1);
        assert!(st.asks.is_empty());
    }

    #[test]
    fn messages_in_transit_wait_for_the_run_and_come_back_when_not_delivered() {
        let mut st = State { echo: true, ..State::default() };
        let mut out = Vec::new();
        // Antes de a execução começar: guardada.
        steer(&mut st, "antes".into());
        assert!(st.cmds.is_empty());
        project(UiEvent::run_started(1), &mut st, &mut out);
        assert_eq!(st.cmds, [UiCommand::Steer("antes".into())]);
        steer(&mut st, "durante".into());
        steer(&mut st, "terceira".into());
        // O Slim repete a mensagem da execução; depois confirma as em trânsito, na ordem.
        project(UiEvent::UserMessageAdded { text: "a mensagem".into() }, &mut st, &mut out);
        project(UiEvent::UserMessageAdded { text: "antes".into() }, &mut st, &mut out);
        project(UiEvent::Notification { message: STEER_LIMIT.into() }, &mut st, &mut out);
        let out_now = no_beats(std::mem::take(&mut out));
        assert_eq!(out_now, [AgentEvent::Steered("antes".into()), AgentEvent::Requeue { text: "durante".into(), shown: false }]);
        // Fim sem entregar: a confirmada volta (sai da conversa) e a pendente fica para o fim.
        project(UiEvent::QueuedUserAdded { text: "antes".into(), position: 0 }, &mut st, &mut out);
        assert_eq!(out, [AgentEvent::Requeue { text: "antes".into(), shown: true }]);
        assert_eq!(st.steers, ["terceira"]);
    }

    #[test]
    fn a_paused_connection_asks_for_a_retry_until_the_run_moves_again() {
        use slim_core::ProviderPhase;
        let phase = |phase, label: &str| UiEvent::ProviderPhaseChanged { phase, label: label.into(), elapsed_ms: 0 };
        let (st, out) = feed(vec![
            phase(ProviderPhase::Connecting, "Connecting to provider"),
            phase(ProviderPhase::Connecting, "Connecting to provider"),
            phase(ProviderPhase::Connecting, "Conexão pausada · /retry para tentar novamente · Esc para cancelar · HTTP 529 overloaded"),
            phase(ProviderPhase::Connecting, "Conexão pausada · /retry para tentar novamente · Esc para cancelar · HTTP 529 overloaded"),
            phase(ProviderPhase::Connecting, "Retry solicitado · aguardando intervalo do provedor"),
            phase(ProviderPhase::FirstSemantic, "Provider responding"),
        ]);
        assert!(!st.paused);
        assert_eq!(
            out,
            [
                AgentEvent::Activity("Conectando ao provedor".into()),
                AgentEvent::Paused(Some("HTTP 529 overloaded".into())),
                AgentEvent::Paused(None),
                AgentEvent::Activity("Retry solicitado · aguardando intervalo do provedor".into()),
                AgentEvent::Activity("O provedor está respondendo".into()),
            ],
            "o mesmo rótulo não se repete e a pausa some quando a execução anda"
        );
        assert_eq!(phase_label(ProviderPhase::PreparingTool, "Preparing tool · shell"), "Preparando ferramenta · shell");
        assert_eq!(phase_label(ProviderPhase::PreparingTool, "Preparing tool · codemode · 1.2 KiB"), "Preparando programa · 1.2 KiB");
        assert_eq!(phase_label(ProviderPhase::PreparingTool, "Preparing tool · codemode"), "Preparando programa");
        assert_eq!(paused_reason("Conexão pausada"), Some(String::new()));
        assert_eq!(paused_reason("Conectando"), None);
    }

    #[test]
    fn the_context_estimate_fills_the_meter_once_per_change() {
        let est = |used, window| UiEvent::UsageEstimate { request_id: 1, context_tokens: used, context_window_tokens: window };
        let (st, out) = feed(vec![est(10, 0), est(1_000, 200_000), est(1_000, 200_000), UiEvent::UsageEstimateForRun { run_id: 1, request_id: 2, context_tokens: 5_000, context_window_tokens: 200_000 }]);
        assert_eq!(st.context, (5_000, 200_000));
        assert_eq!(out, [AgentEvent::Context { used: 1_000, window: 200_000 }, AgentEvent::Context { used: 5_000, window: 200_000 }], "janela desconhecida não conta");
    }

    #[test]
    fn idle_engines_retire_past_the_limit_oldest_first_and_never_with_a_job() {
        // Entradas falsas no conjunto global, com números que nenhum motor de verdade usa.
        let base = u64::MAX - 100;
        let now = Instant::now();
        let mut rxs = Vec::new();
        {
            let mut pool = lock(&POOL);
            for i in 0..(MAX_IDLE as u64 + 2) {
                let (tx, rx) = channel();
                rxs.push(rx);
                let at = now.checked_sub(Duration::from_secs(100 - i)).unwrap_or(now);
                let job_list = if i == 0 { vec![job("job_1", "running")] } else { Vec::new() };
                // O 1 teve um job que acabou de terminar (o despertar pode estar vindo); o 4 tem a
                // saída de um `!` esperando a próxima mensagem.
                let job_ended = (i == 1).then_some(now);
                pool.insert(base + i, HostEntry { tx: Some(tx), key: EngineKey::of(&req(None, Autonomy::Full, "", "")), cwd: PathBuf::from("/teste-ocioso"), session: Some(format!("s{i}")), idle_since: Some(at), jobs: usize::from(i == 0), job_list, job_ended, shell_notes: i == 4, ..HostEntry::default() });
            }
        }
        // O último a ficar parado confere o limite: o mais antigo tem job e o seguinte espera o
        // despertar; fecham os dois depois deles.
        mark_idle(base + MAX_IDLE as u64 + 1, now);
        let closed: Vec<u64> = lock(&POOL).iter().filter(|(k, e)| **k >= base && e.tx.is_none()).map(|(k, _)| *k - base).collect();
        assert_eq!(closed, [2, 3]);
        assert!(matches!(rxs[2].try_recv(), Ok(HostMsg::Shutdown)));
        assert!(rxs[1].try_recv().is_err());
        assert_eq!(jobs(Path::new("/teste-ocioso"), "s0").len(), 1);
        // O login mudou: o parado sem nada a perder fecha; os outros ficam marcados para depois.
        retire_idle_where(|k, _| k >= base);
        let pool = lock(&POOL);
        for keep in [0, 1, 4] {
            assert!(pool[&(base + keep)].tx.is_some() && pool[&(base + keep)].stale, "{keep}");
        }
        assert!(pool[&(base + 5)].tx.is_none());
        drop(pool);
        lock(&POOL).retain(|k, _| *k < base);
    }

    #[test]
    fn cache_value_aware_eviction_preserves_warm_kv_cache_over_newer_cold_idle() {
        let base = u64::MAX - 200;
        let now = Instant::now();
        let mut rxs = Vec::new();
        {
            let mut pool = lock(&POOL);
            for i in 0..(MAX_IDLE as u64 + 1) {
                let (tx, rx) = channel();
                rxs.push(rx);
                // Entry 0 is oldest by `idle_since`, but holds a warm 80k KV-cache prefix.
                // Entry 1 is newer by `idle_since`, but cold (0 cached prefix tokens).
                let idle_at = now.checked_sub(Duration::from_secs(60 - i)).unwrap_or(now);
                let cached_prefix = if i == 0 { 80_000 } else { 0 };
                pool.insert(
                    base + i,
                    HostEntry {
                        tx: Some(tx),
                        key: EngineKey::of(&req(None, Autonomy::Full, "", "")),
                        cwd: PathBuf::from("/teste-kv-evict"),
                        session: Some(format!("kv{i}")),
                        idle_since: Some(idle_at),
                        last_provider_activity: Some(now.checked_sub(Duration::from_secs(30)).unwrap_or(now)),
                        cached_prefix_tokens: cached_prefix,
                        ..HostEntry::default()
                    },
                );
            }
        }
        mark_idle(base + MAX_IDLE as u64, now);
        {
            let pool = lock(&POOL);
            assert!(pool[&base].tx.is_some(), "warm 80k KV-cache engine must be preserved");
            assert!(pool[&(base + 1)].tx.is_none(), "cold idle engine must be evicted first");
        }
        lock(&POOL).retain(|k, _| *k < base);
    }

    fn job(id: &str, state: &str) -> ShellJobInfo {
        ShellJobInfo { id: id.into(), command: "sleep 9".into(), origin: "user".into(), state: state.into(), elapsed_ms: 2_500, exit_code: None, output_bytes: 0 }
    }

    fn admission(n: u64) -> PromptAdmission {
        PromptAdmission { id: PromptId(n), generation: PromptGeneration(0), origin: PromptOrigin::Direct }
    }

    /// Uma mensagem esperando o Slim confirmar o modo e `images` imagens.
    fn gated(mode: Option<OperatingMode>, images: usize) -> State {
        let a = admission(7);
        State { admission: Some(a), gate: Some(Gate { mode, images, refused: false, prompt: Some(UiCommand::PreparePrompt { prompt: "oi".into(), admission: a }), since: Instant::now() }), ..State::default() }
    }

    fn feed_into(mut st: State, events: Vec<UiEvent>) -> (State, Vec<AgentEvent>) {
        let mut out = Vec::new();
        for ev in events {
            project(ev, &mut st, &mut out);
        }
        (st, out)
    }

    #[test]
    fn the_message_goes_only_after_the_mode_and_the_images_are_confirmed() {
        let prepare = UiCommand::PreparePrompt { prompt: "oi".into(), admission: admission(7) };
        let (st, _) = feed_into(gated(Some(OperatingMode::Plan), 1), vec![UiEvent::ModeChanged { mode: OperatingMode::Auto }]);
        assert!(st.cmds.is_empty() && st.gate.is_some(), "outro modo não confirma");
        let (st, _) = feed_into(gated(Some(OperatingMode::Plan), 1), vec![UiEvent::ModeChanged { mode: OperatingMode::Plan }]);
        assert!(st.cmds.is_empty(), "falta a imagem");
        let (st, out) = feed_into(st, vec![UiEvent::AttachmentsChanged { labels: vec!["a.png".into()] }]);
        assert_eq!(st.cmds, [prepare.clone()]);
        assert!(st.gate.is_none() && st.end.is_none() && out.is_empty());
        assert_eq!((st.mode, st.attached.as_deref()), (Some(OperatingMode::Plan), Some(&["a.png".to_string()][..])));
        // A imagem recusada encerra a mensagem com o motivo, sem mandar.
        let (st, out) = feed_into(gated(None, 1), vec![UiEvent::Notification { message: "image: arquivo grande".into() }]);
        assert!(st.cmds.is_empty() && st.end == Some(End::Failed));
        assert_eq!(out, [AgentEvent::Error("O Slim não anexou a imagem da mensagem: image: arquivo grande".into())]);
        // Ocupado (um job acordou o agente): conta as respostas e não manda; a mensagem espera.
        let (st, out) = feed_into(gated(Some(OperatingMode::Auto), 1), vec![UiEvent::Notification { message: BUSY_MODE.into() }, UiEvent::Notification { message: BUSY.into() }]);
        assert!(st.busy && st.gate.is_none() && st.cmds.is_empty() && st.end.is_none() && out.is_empty());
        // Um aviso comum durante a espera é só um aviso.
        let (st, out) = feed_into(gated(None, 1), vec![UiEvent::Notification { message: "MCP pronto".into() }]);
        assert!(st.gate.is_some() && out == [AgentEvent::Raw("MCP pronto".into())]);
    }

    #[test]
    fn the_prompt_answers_follow_only_its_own_admission() {
        let mine = admission(7);
        let base = || State { admission: Some(mine), ..State::default() };
        let busy = UiEvent::PromptPreparationFailed { admission: mine, message: BUSY_PROMPT.into() };
        let (st, out) = feed_into(base(), vec![busy.clone()]);
        assert!(st.busy && st.end.is_none() && out.is_empty(), "ocupado com outra execução: espera");
        // A mensagem já começou: a mesma recusa é um erro dela.
        let started = UiEvent::PromptRunStarted { admission: mine, run_id: 1, max_mutating_tool_calls: 0, max_read_tool_calls: 0, max_turns: 0 };
        let (st, _) = feed_into(base(), vec![started, busy]);
        assert!(st.ours && st.end == Some(End::Failed));
        let (st, out) = feed_into(base(), vec![UiEvent::PromptPreparationFailed { admission: mine, message: "@x: fora do workspace".into() }]);
        assert!(st.end == Some(End::Failed) && out == [AgentEvent::Error("@x: fora do workspace".into())]);
        // De outra mensagem: não é com esta.
        let (st, out) = feed_into(base(), vec![UiEvent::PromptPreparationFailed { admission: admission(8), message: "x".into() }, UiEvent::PromptPreparationCancelled { admission: admission(8) }]);
        assert!(st.end.is_none() && out.is_empty());
        let (st, _) = feed_into(base(), vec![UiEvent::PromptPreparationCancelled { admission: mine }]);
        assert_eq!(st.end, Some(End::Cancelled));
        // Skill sem tarefa: o motivo é o aviso seguinte.
        let (st, out) = feed_into(base(), vec![UiEvent::PromptPreparationHandled { admission: mine, restore_draft: None }, UiEvent::Notification { message: "Use /revisar TAREFA".into() }]);
        assert!(st.end == Some(End::Failed) && out == [AgentEvent::Error("Use /revisar TAREFA".into())]);
        // As respostas a um pedido de parada que chegou tarde não aparecem.
        let (_, out) = feed(vec![UiEvent::Notification { message: "No prompt preparation is active".into() }]);
        assert!(out.is_empty());
    }

    #[test]
    fn the_last_line_of_a_running_tool_is_the_activity_until_its_output_arrives() {
        let (b, c) = tool("t1");
        let progress = |p: &str| UiEvent::ToolProgress { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), preview: p.into(), content_handle: None };
        let (_, out) = feed(vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), arguments_summary: "command=cargo build".into() },
            progress("  Compiling a  "),
            progress("   "),
            UiEvent::ToolOutput { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), output: "ok".into(), content_handle: None },
            progress("exit 0"),
        ]);
        let acts: Vec<_> = out.iter().filter(|e| matches!(e, AgentEvent::Activity(_))).collect();
        assert_eq!(acts, [&AgentEvent::Activity("shell: Compiling a".into())]);
        // Sem a chamada começada (veio depois do fim), nada muda.
        let (_, out) = feed(vec![progress("tarde")]);
        assert_eq!(out, [AgentEvent::Beat]);
    }

    #[test]
    fn a_person_shell_command_ends_when_slim_says_it_finished() {
        let (b, c) = tool("u1");
        let shell = || State { shell: Some(3), ..State::default() };
        let (st, out) = feed_into(shell(), vec![
            UiEvent::ToolStarted { batch_id: b.clone(), call_id: c.clone(), name: "shell".into(), arguments_summary: "! ls -la".into() },
            UiEvent::ToolEnded { batch_id: b, call_id: c, name: "shell".into(), success: true, duration_ms: 1 },
            UiEvent::UserShellFinished { request_id: 9 },
        ]);
        assert!(st.end.is_none(), "o fim de outro pedido não conta");
        assert_eq!(no_beats(out)[0], AgentEvent::ToolStart { id: "u1".into(), name: "shell".into(), input: r#"{"command":"ls -la"}"#.into() });
        let (st, out) = feed_into(st, vec![UiEvent::UserShellFinished { request_id: 3 }]);
        assert!(st.end == Some(End::Completed) && st.shell.is_none());
        assert_eq!(st.notes, Some(true), "a saída espera a próxima mensagem dentro do motor");
        assert_eq!(out, [AgentEvent::Done { summary: String::new(), is_error: false }]);
        // Sem ter rodado: o aviso de antes é o motivo.
        let (st, out) = feed_into(shell(), vec![UiEvent::Notification { message: "! commands require Auto mode".into() }, UiEvent::UserShellFinished { request_id: 3 }]);
        assert!(st.end == Some(End::Failed) && out == [AgentEvent::Error("! commands require Auto mode".into())]);
    }

    #[test]
    fn job_output_and_the_mcp_list_become_notices() {
        let output = slim_core::runtime::ShellJobOutput { text: "fim".into(), start_offset: 0, output_bytes: 3, next_offset: 3, truncated: false, log_path: None };
        let ready = McpServerView { name: "docs".into(), transport: "stdio", status: McpStatusView::Ready, tools: Some(1), ..McpServerView::default() };
        let auth = McpServerView { name: "web".into(), transport: "http", status: McpStatusView::NeedsAuth, error: Some("401\nmais".into()), ..McpServerView::default() };
        let (st, _) = feed(vec![
            UiEvent::JobOutput { id: "job_1".into(), offset: None, before: None, output: Box::new(output) },
            UiEvent::McpServersChanged { servers: vec![ready, auth] },
            UiEvent::JobsChanged { jobs: vec![job("job_1", "running")] },
            UiEvent::McpAuthorization { name: "web".into(), url: String::from("https://exemplo.invalid/auth").into(), browser_opened: false },
        ]);
        assert_eq!(st.notices, [
            Notice::JobOutput { id: "job_1".into(), command: String::new(), text: "fim".into() },
            Notice::McpLogin { name: "web".into(), url: "https://exemplo.invalid/auth".into(), opened: false },
        ]);
        assert_eq!(st.mcp.as_deref(), Some("Servidores MCP:\n• docs (stdio) · conectado · 1 ferramenta\n• web (http) · precisa entrar (/mcp login NOME) · 401"));
        assert_eq!(st.jobs.as_ref().map(Vec::len), Some(1));
        assert_eq!(mcp_lines(&[]), "Nenhum servidor MCP configurado para este projeto.");
    }

    #[test]
    fn a_message_goes_to_the_live_engine_even_with_an_older_one_still_closing() {
        // Números que nenhum motor de verdade usa; o que fecha vem antes na ordem do conjunto.
        let (closing, live) = (u64::MAX - 300, u64::MAX - 299);
        let cwd = PathBuf::from("/teste-motor-duplicado");
        let mut base = req(Some("s-dup"), Autonomy::Full, "", "oi");
        base.cwd = cwd.clone();
        let (tx, rx) = channel();
        {
            let mut pool = lock(&POOL);
            let entry = |tx| HostEntry { tx, key: EngineKey::of(&base), cwd: cwd.clone(), session: Some("s-dup".into()), config: config_stamp(&cwd), ..HostEntry::default() };
            pool.insert(closing, entry(None));
            pool.insert(live, entry(Some(tx)));
        }
        let (handle, sub) = pair();
        open(base.clone(), HostMsg::Prompt { req: base, sub });
        assert!(matches!(rx.try_recv(), Ok(HostMsg::Prompt { .. })), "foi para o motor vivo, sem abrir outro");
        lock(&POOL).retain(|k, _| *k != closing && *k != live);
        drop(handle);
    }

    #[test]
    fn a_changed_slim_toml_reloads_the_mcp_once_on_an_engine_with_jobs_running() {
        let id = u64::MAX - 298;
        let cwd = PathBuf::from("/teste-config-mudou");
        let mut base = req(Some("s-cfg"), Autonomy::Full, "", "oi");
        base.cwd = cwd.clone();
        let (tx, rx) = channel();
        let (commands, sent) = channel();
        let old = ConfigStamp([Some((SystemTime::UNIX_EPOCH, 1)), None]);
        lock(&POOL).insert(id, HostEntry { tx: Some(tx), commands: Some(commands), key: EngineKey::of(&base), cwd: cwd.clone(), session: Some("s-cfg".into()), jobs: 1, config: old, ..HostEntry::default() });
        let mut warned = Vec::new();
        for _ in 0..2 {
            let (handle, sub) = pair();
            open(base.clone(), HostMsg::Prompt { req: base.clone(), sub });
            assert!(matches!(rx.try_recv(), Ok(HostMsg::Prompt { .. })), "o motor com job fica");
            warned.push(handle.rx.try_iter().any(|e| matches!(e, AgentEvent::Raw(t) if t.starts_with("O slim.toml mudou"))));
        }
        assert_eq!(warned, [true, false], "avisa uma vez");
        assert_eq!(sent.try_iter().collect::<Vec<_>>(), [UiCommand::McpRefresh], "recarrega o MCP uma vez");
        lock(&POOL).remove(&id);
    }

    #[test]
    fn a_message_waiting_for_a_run_comes_back_to_the_queue_when_it_does_not_go() {
        let (handle, sub) = pair();
        let mut run = Run::new(sub, State::default());
        let sub = run.sub.take().unwrap();
        run.after = Some(req(None, Autonomy::Full, "", "depois"));
        // Parada pela pessoa, a mensagem que ela mandou com a execução fora de vista não volta.
        requeue(&mut run, &sub, false);
        assert!(handle.rx.try_recv().is_err() && run.after.is_some());
        // Escrita com a execução do job à vista, ou o motor caiu: volta para a fila do app.
        run.queued = true;
        requeue(&mut run, &sub, false);
        assert_eq!(handle.rx.try_recv(), Ok(AgentEvent::Requeue { text: "depois".into(), shown: true }));
        assert!(run.after.is_none());
        run.after = Some(req(None, Autonomy::Full, "", "outra"));
        run.queued = false;
        requeue(&mut run, &sub, true);
        assert_eq!(handle.rx.try_recv(), Ok(AgentEvent::Requeue { text: "outra".into(), shown: true }));
        // As em trânsito que o Slim não entregou voltam antes, na ordem em que foram escritas.
        run.st.steers.push_back("mandada".into());
        run.st.steer_backlog.push("guardada".into());
        run.after = Some(req(None, Autonomy::Full, "", "depois"));
        requeue(&mut run, &sub, false);
        assert_eq!(handle.rx.try_iter().collect::<Vec<_>>(), [AgentEvent::Requeue { text: "mandada".into(), shown: false }, AgentEvent::Requeue { text: "guardada".into(), shown: false }]);
        assert!(run.st.steers.is_empty() && run.st.steer_backlog.is_empty() && run.after.is_some());
        sub.finish(None);
    }

    #[test]
    fn a_message_in_transit_does_not_go_after_the_run_ended() {
        let mut st = State::default();
        let mut out = Vec::new();
        // Antes de começar: guardada para quando começar.
        steer(&mut st, "antes".into());
        assert!(st.cmds.is_empty() && st.steer_backlog == ["antes"]);
        project(UiEvent::run_started(1), &mut st, &mut out);
        assert_eq!(take_commands(&mut st), [UiCommand::Steer("antes".into())], "com a execução em curso, vai");
        // Escrita na mesma volta em que o Slim terminou: não vai (seria respondida sem execução).
        steer(&mut st, "tarde".into());
        st.cmds.push(UiCommand::McpRefresh);
        project(UiEvent::RunCompleted { run_id: 1 }, &mut st, &mut out);
        assert_eq!(take_commands(&mut st), [UiCommand::McpRefresh], "os outros comandos vão");
        assert_eq!(st.steer_backlog, ["tarde"]);
        assert_eq!(st.steers, ["antes"]);
        // No fim, as duas voltam para a fila do app.
        let (handle, sub) = pair();
        let mut run = Run::new(sub, st);
        let sub = run.sub.take().unwrap();
        requeue(&mut run, &sub, false);
        assert_eq!(handle.rx.try_iter().collect::<Vec<_>>(), [AgentEvent::Requeue { text: "antes".into(), shown: false }, AgentEvent::Requeue { text: "tarde".into(), shown: false }]);
        sub.finish(None);
    }

    #[test]
    fn the_config_stamp_changes_when_the_project_slim_toml_changes() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = config_stamp(&dir);
        assert_eq!(config_stamp(&dir), before, "sem mudança, a mesma impressão");
        let file = slim_cli::project_config_path(&dir);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[mcp]\n").unwrap();
        let written = config_stamp(&dir);
        assert_ne!(written, before, "o slim.toml do projeto apareceu");
        std::fs::write(&file, "[mcp]\n# outro\n").unwrap();
        assert_ne!(config_stamp(&dir), written, "o tamanho mudou");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_commands_are_the_ones_of_the_terminal() {
        assert_eq!(mcp_command("/mcp"), Ok(UiCommand::McpRefresh));
        assert_eq!(mcp_command("/mcp list"), Ok(UiCommand::McpRefresh));
        assert_eq!(mcp_command("/mcp trust"), Ok(UiCommand::McpTrust { trust: true, name: None }));
        assert_eq!(mcp_command("/mcp untrust docs"), Ok(UiCommand::McpTrust { trust: false, name: Some("docs".into()) }));
        assert_eq!(mcp_command("/mcp  login  web "), Ok(UiCommand::McpLogin { name: "web".into(), redirect_url: None }));
        assert_eq!(mcp_command("/mcp logout web"), Ok(UiCommand::McpLogout { name: "web".into() }));
        assert_eq!(mcp_command("/mcp reconnect web"), Ok(UiCommand::McpReconnect { name: "web".into() }));
        assert_eq!(mcp_command("/mcp enable web"), Ok(UiCommand::McpEnable { name: "web".into(), enabled: true }));
        assert_eq!(mcp_command("/mcp disable web"), Ok(UiCommand::McpEnable { name: "web".into(), enabled: false }));
        assert_eq!(mcp_command("/mcp login web https://x/cb"), Ok(UiCommand::McpLogin { name: "web".into(), redirect_url: Some("https://x/cb".into()) }));
        assert_eq!(mcp_command("/mcp reload"), Ok(UiCommand::McpRefresh));
        assert_eq!(mcp_command("/mcp disconnect web"), Ok(UiCommand::McpDisconnect { name: "web".into() }));
        assert_eq!(mcp_command("/mcp remove web"), Ok(UiCommand::McpRemove { name: "web".into() }));
        assert_eq!(mcp_command("/mcp rm web"), Ok(UiCommand::McpRemove { name: "web".into() }));
        assert_eq!(
            mcp_command("/mcp add docs npx -y 'pacote com espaço' --global"),
            Ok(UiCommand::McpAdd { name: "docs".into(), command: Some("npx".into()), args: vec!["-y".into(), "pacote com espaço".into()], url: None, global: true })
        );
        assert_eq!(
            mcp_command("/mcp add web --url https://x/mcp"),
            Ok(UiCommand::McpAdd { name: "web".into(), command: None, args: Vec::new(), url: Some("https://x/mcp".into()), global: false })
        );
        assert!(mcp_command("/mcp add 'nome ruim' npx").unwrap_err().contains("Nome de servidor inválido"));
        assert!(mcp_command("/mcp add web \"sem fim").unwrap_err().starts_with("/mcp: "));
        for bad in [
            "/mcp login", "/mcp enable", "/mcp ligar x", "/mcp login a b c", "/mcp remove", "/mcp disconnect a b", "/mcp add", "/mcp add web",
            "/mcp add web --url", "/mcp add web -x", "/mcp list a", "/mcpx", "/jobs",
        ] {
            assert!(mcp_command(bad).is_err(), "{bad:?}");
        }
    }

    /// O motor parado dorme até o próximo prazo dele, não em voltas curtas: e nunca dorme zero
    /// (seria um laço sem pausa) nem além do teto.
    #[test]
    fn idle_engine_sleeps_until_its_next_deadline() {
        let now = Instant::now();
        let mut e = HostEntry { tx: Some(channel::<HostMsg>().0), ..HostEntry::default() };
        // Recém-parado, sem nada pendente: o prazo é o de ociosidade, bem além do teto.
        assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
        // Faltando pouco para o limite de ociosidade: acorda logo depois dele.
        if let Some(since) = now.checked_sub(IDLE_LIFE - Duration::from_millis(300)) {
            let w = idle_wait(&e, since, now);
            assert!(w > Duration::from_millis(300) && w < Duration::from_millis(400), "{w:?}");
            assert!(!idle_expired(&e, since));
        }
        // Login mudado e um job que acabou há pouco: acorda quando o `WAKE_GRACE` vence.
        e.stale = true;
        e.job_ended = now.checked_sub(WAKE_GRACE - Duration::from_millis(500));
        if e.job_ended.is_some() {
            let w = idle_wait(&e, now, now);
            assert!(w > Duration::from_millis(500) && w < Duration::from_millis(600), "{w:?}");
        }
        // Prazo vencido, mas o motor fica por outro motivo (job rodando): espera o teto, nunca zero.
        e.job_ended = now.checked_sub(WAKE_GRACE + Duration::from_secs(1));
        e.jobs = 1;
        assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
        // Login mudado com job rodando e nenhum terminado: só o `WakeSignal` muda isso.
        e.job_ended = None;
        assert_eq!(idle_wait(&e, now, now), IDLE_WAIT_MAX);
    }

    #[test]
    fn an_engine_waits_for_the_wake_of_a_job_that_just_ended() {
        let live = || HostEntry { tx: Some(channel::<HostMsg>().0), ..HostEntry::default() };
        let mut e = live();
        note_jobs(&mut e, &[job("job_1", "running"), job("job_2", "exited")]);
        assert_eq!((e.jobs, e.job_ended.is_none()), (1, true), "só os que rodam contam");
        assert!(!closable(&e));
        // O job terminou: o despertar do agente pode estar a caminho, então o motor não fecha,
        // nem com o login mudado.
        note_jobs(&mut e, &[job("job_1", "exited")]);
        assert!(e.jobs == 0 && e.job_ended.is_some());
        e.stale = true;
        assert!(!closable(&e) && !idle_expired(&e, Instant::now()));
        // Passada a espera, fecha.
        e.job_ended = Instant::now().checked_sub(WAKE_GRACE + Duration::from_secs(1));
        assert!(closable(&e) && idle_expired(&e, Instant::now()));
        // A mesma conta sem fim de job não marca nada; a saída de um `!` esperando também segura.
        let mut e = live();
        note_jobs(&mut e, &[]);
        assert!(e.job_ended.is_none() && closable(&e));
        e.shell_notes = true;
        e.stale = true;
        assert!(!closable(&e) && !idle_expired(&e, Instant::now()));
        // O motor já fechando não fecha de novo.
        let mut e = HostEntry { stale: true, ..HostEntry::default() };
        assert!(!idle_expired(&e, Instant::now()));
        // Ociosidade: conta do fim do último job, se ele acabou depois de o motor parar.
        e.tx = Some(channel::<HostMsg>().0);
        e.stale = false;
        let now = Instant::now();
        if let Some(long_ago) = now.checked_sub(IDLE_LIFE + Duration::from_secs(10)) {
            assert!(idle_expired(&e, long_ago), "parado há mais que o limite");
            e.job_ended = now.checked_sub(WAKE_GRACE + Duration::from_secs(1));
            assert!(!idle_expired(&e, long_ago), "o job acabou há pouco: a conta recomeça dali");
        }
    }

    #[test]
    fn the_idle_engine_follows_the_mode_of_the_conversation() {
        let mut m = Modes::new(OperatingMode::Auto);
        assert_eq!(m.switch_for(OperatingMode::Auto), None, "no mesmo modo, nada a mandar");
        assert_eq!(m.sync(), None);
        // A pessoa trocou para Planejar com o motor parado: ele troca já, uma vez.
        m.want = Some(OperatingMode::Plan);
        assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::Plan)));
        assert_eq!(m.sync(), None, "esperando a confirmação");
        // Um comando do automático com a troca no caminho: outro SetMode antes dele (o canal é FIFO).
        assert_eq!(m.switch_for(OperatingMode::Auto), Some(UiCommand::SetMode(OperatingMode::Auto)));
        m.confirmed(OperatingMode::Plan);
        assert_eq!(m.sync(), None, "o último pedido ainda vai ser confirmado");
        m.confirmed(OperatingMode::Auto);
        assert_eq!((m.now, m.sent), (OperatingMode::Auto, None));
        assert_eq!(m.sync(), None);
        // Recusado (o motor estava ocupado com uma execução que começou sozinho): pede de novo.
        m.want = Some(OperatingMode::ReadOnly);
        assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::ReadOnly)));
        m.settled();
        assert_eq!(m.sync(), Some(UiCommand::SetMode(OperatingMode::ReadOnly)));
    }

    #[test]
    fn modes_and_commands_go_only_to_the_live_engine_of_the_conversation() {
        let cwd = PathBuf::from("/teste-modo-vivo");
        let id = u64::MAX - 1000;
        let (tx, rx) = channel();
        lock(&POOL).insert(id, HostEntry { tx: Some(tx), cwd: cwd.clone(), session: Some("s-modo".into()), ..HostEntry::default() });
        assert!(set_mode(&cwd, "s-modo", OperatingMode::Plan));
        assert!(matches!(rx.try_recv(), Ok(HostMsg::Mode(OperatingMode::Plan))));
        assert!(job_control(&cwd, "s-modo", "job_1", true, OperatingMode::Auto));
        assert!(matches!(rx.try_recv(), Ok(HostMsg::Command { base: None, command: UiCommand::JobControl { interrupt: true, .. }, mode: Some(OperatingMode::Auto) })));
        assert!(job_output(&cwd, "s-modo", "job_1"));
        assert!(matches!(rx.try_recv(), Ok(HostMsg::Command { command: UiCommand::JobOutput { .. }, mode: None, .. })));
        assert!(compact_live(&cwd, "s-modo", "curto".into()));
        assert!(matches!(rx.try_recv(), Ok(HostMsg::Command { command: UiCommand::Compact { .. }, mode: None, .. })));
        assert!(!set_mode(&cwd, "outra", OperatingMode::Plan), "sem motor aberto");
        lock(&POOL).get_mut(&id).unwrap().tx = None;
        assert!(!set_mode(&cwd, "s-modo", OperatingMode::Auto), "o motor que está fechando não recebe");
        lock(&POOL).remove(&id);
    }

    #[test]
    fn the_end_with_open_tasks_says_how_many_are_left() {
        use slim_tui::api::TodoItemStatus::*;
        let list = todos(&[("ler", Completed), ("editar", InProgress), ("testar", Blocked), ("x", Cancelled)]);
        let (_, out) = feed(vec![UiEvent::run_started(1), list.clone(), UiEvent::RunCompleted { run_id: 1 }]);
        let n = out.len();
        assert_eq!(out[n - 2], AgentEvent::Raw("Execução encerrada; 2 tarefa(s) registrada(s) continuam pendentes.".into()), "{out:?}");
        assert!(matches!(out[n - 1], AgentEvent::Done { is_error: false, .. }));
        // Tudo feito, ou o fim de um /compact: só o fim.
        let (_, out) = feed(vec![UiEvent::run_started(1), todos(&[("ler", Completed), ("x", Cancelled)]), UiEvent::RunCompleted { run_id: 1 }]);
        assert!(!out.iter().any(|e| matches!(e, AgentEvent::Raw(_))), "{out:?}");
        let (_, out) = feed_into(State { compact: true, ..State::default() }, vec![UiEvent::run_started(1), list, UiEvent::RunCompleted { run_id: 1 }]);
        assert!(!out.iter().any(|e| matches!(e, AgentEvent::Raw(_))), "{out:?}");
    }

    #[test]
    fn a_new_assistant_turn_is_a_new_message() {
        let delta = |t: &str| UiEvent::AssistantDelta { text: t.into() };
        let (_, out) = feed(vec![delta("a"), delta("b"), UiEvent::AssistantEnded, delta(""), delta("c"), delta("d")]);
        let td = |t: &str| AgentEvent::TextDelta(t.into());
        assert_eq!(no_beats(out), [td("a"), td("b"), td(""), AgentEvent::Text("c".into()), td("d")]);
    }

    #[test]
    fn the_refusals_that_need_recovery_are_recognized() {
        let torn = "O Slim não iniciou: durable resume: resume requires explicit recovery before using a torn durable session tail";
        assert_eq!(recovery_needed(torn), Some(Recovery::Repair));
        assert_eq!(recovery_needed("resume requires explicit recovery before appending to a session without a final separator"), Some(Recovery::Repair));
        let pending = "resume requires an explicit decision for existing pending, claimed, or suspended durable work; inspect prior effects, then use Slim --headless --recover PATH --abandon-pending to abandon without replay";
        assert_eq!(recovery_needed(pending), Some(Recovery::AbandonPending));
        for other in ["resume preflight failed: No such file or directory", "resume rejected invalid durable session: x", ""] {
            assert_eq!(recovery_needed(other), None, "{other:?}");
        }
        assert!(recover_session(Path::new("/proj"), "../fora", false).unwrap_err().contains("inválido"));
    }

    #[test]
    fn images_leave_the_text_and_other_mentions_stay_for_slim() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-anexos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (proj, fora) = (dir.join("proj"), dir.join("fora"));
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::create_dir_all(&fora).unwrap();
        for f in [proj.join("tela.png"), proj.join("minha foto.JPG"), proj.join("src/a.rs"), proj.join("meu arquivo.txt"), fora.join("b.txt"), fora.join("c.webp")] {
            std::fs::write(f, b"x").unwrap();
        }
        let c_webp = fora.join("c.webp");
        let prompt = format!("veja (@tela.png), @minha foto.JPG e @{}; leia @src/a.rs, @meu arquivo.txt, @../fora/b.txt, @{} e @nada.png e mail@x.png", c_webp.display(), fora.join("b.txt").display());
        let a = split_attachments(&proj, &prompt);
        assert_eq!(a.images, [proj.join("tela.png"), proj.join("minha foto.JPG"), c_webp]);
        assert_eq!(a.text, format!("veja ([imagem: tela.png]), [imagem: minha foto.JPG] e [imagem: c.webp]; leia @src/a.rs, @meu arquivo.txt, @../fora/b.txt, @{} e @nada.png e mail@x.png", fora.join("b.txt").display()));
        assert_eq!(a.notes.len(), 3, "{:?}", a.notes);
        assert!(a.notes[0].starts_with("meu arquivo.txt tem espaço no nome"));
        assert!(a.notes[1].starts_with("../fora/b.txt está fora da pasta do projeto"));
        assert!(a.notes[2].contains("fora/b.txt está fora da pasta do projeto"));
        // Sem `@` de arquivo, o texto segue igual (só sem os espaços das pontas).
        assert_eq!(split_attachments(&proj, "  @todos olhem  ").text, "@todos olhem");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn images_are_checked_before_the_message_goes() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-imagens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ok.png"), b"png").unwrap();
        std::fs::write(dir.join("vazia.png"), b"").unwrap();
        std::fs::File::create(dir.join("grande.png")).unwrap().set_len(slim_cli::MAX_IMAGE_BYTES + 1).unwrap();
        assert_eq!(check_images(&dir, "veja @ok.png"), Ok(()));
        assert!(check_images(&dir, "@vazia.png").unwrap_err().contains("está vazia"));
        assert!(check_images(&dir, "@grande.png").unwrap_err().contains("MiB"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("ok.png"), dir.join("atalho.png")).unwrap();
            assert!(check_images(&dir, "@atalho.png").unwrap_err().contains("arquivo comum"));
        }
        let many = (0..=MAX_IMAGES).map(|_| "@ok.png").collect::<Vec<_>>().join(" ");
        assert!(check_images(&dir, &many).unwrap_err().contains("no máximo 8"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_project_skills_follow_the_slash_rule_of_the_terminal() {
        assert!(slash_skill_name("revisar-pr") && slash_skill_name("a.b_c"));
        for bad in ["", "com espaço", "a/b", "compact", "swarm!"] {
            assert!(!slash_skill_name(bad), "{bad:?}");
        }
        assert!(!slash_skill_name(&"x".repeat(129)));
        let dir = std::env::temp_dir().join(format!("slim-desktop-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, about) in [("revisar", "Revisa as mudanças\ncom calma"), ("compact", "nativo")] {
            let d = dir.join(".slim").join("skills").join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), format!("---\nname: {name}\ndescription: {}\n---\ncorpo\n", about.replace('\n', " "))).unwrap();
        }
        let skills = workspace_skills(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(skills.contains(&("revisar".to_string(), "Revisa as mudanças com calma".to_string())), "{skills:?}");
        assert!(!skills.iter().any(|(n, _)| n == "compact"), "comando do Slim não vira skill: {skills:?}");
        assert!(workspace_skills(Path::new("/caminho/que/nao/existe")).is_empty());
    }

    #[test]
    fn a_cold_resume_goes_on_only_after_slim_restores_the_same_session() {
        let note = |m: &str| UiEvent::Notification { message: m.into() };
        let restored = |id: &str| UiEvent::SessionRestored { session_id: SessionId(id.into()), cwd: "/proj".into(), messages: Vec::new(), skill_names: Vec::new() };
        assert_eq!(resume_event(restored("s1"), "s1", false), Resume::Restored);
        assert_eq!(resume_event(note(RESUMED), "s1", true), Resume::Closed);
        // As recusas do Slim: a sessão não vira outra, calada.
        for refusal in [
            "Sessão não encontrada neste diretório",
            "A sessão está em uso por outro processo",
            "A sessão não tem conversa concluída para retomar",
            "Sessão não pode ser retomada: durable resume: resume requires explicit recovery before using a torn durable session tail",
            "Identificador de sessão inválido",
        ] {
            assert_eq!(resume_event(note(refusal), "s1", false), Resume::Refused(refusal.into()), "{refusal}");
        }
        assert_eq!(resume_event(UiEvent::RunFailed { run_id: None, message: "transcrição ilegível".into() }, "s1", false), Resume::Refused("transcrição ilegível".into()));
        assert_eq!(resume_event(UiEvent::FatalError { run_id: None, message: "x".into() }, "s1", true), Resume::Refused("x".into()));
        // Outra sessão no lugar da pedida é recusa.
        assert_eq!(resume_event(restored("outra"), "s1", false), Resume::Refused(SESSION_FORKED.into()));
        assert_eq!(resume_event(UiEvent::SessionSnapshot { session_id: SessionId("nova".into()), cwd: "/proj".into(), skill_names: vec![] }, "s1", false), Resume::Refused(SESSION_FORKED.into()));
        // Os avisos da abertura vão para a conversa; depois de retomada, nada mais é recusa.
        assert_eq!(resume_event(note("MCP · falhou: docs. Use /mcp"), "s1", false), Resume::Held("MCP · falhou: docs. Use /mcp".into()));
        assert_eq!(resume_event(note("A sessão está em uso por outro processo"), "s1", true), Resume::Held("A sessão está em uso por outro processo".into()));
        assert_eq!(resume_event(UiEvent::RunFailed { run_id: None, message: "y".into() }, "s1", true), Resume::Held("y".into()));
        assert!(matches!(resume_event(UiEvent::JobsChanged { jobs: vec![] }, "s1", false), Resume::Other(UiEvent::JobsChanged { .. })));
        assert!(matches!(resume_event(note("Job em segundo plano concluído · x"), "s1", false), Resume::Other(_)));
        assert!(resume_refused("Sessão não pode ser retomada: x") && !resume_refused("MCP · falhou"));
    }

    #[test]
    fn a_compact_or_a_shell_command_ignores_the_notices_of_the_opening() {
        let note = |m: &str| UiEvent::Notification { message: m.into() };
        let compact = || State { compact: true, ..State::default() };
        // A confirmação da retomada e o aviso do MCP não encerram o /compact.
        let (st, out) = feed_into(compact(), vec![note(RESUMED), note("MCP · falhou: docs. Use /mcp")]);
        assert!(st.end.is_none(), "{out:?}");
        assert_eq!(out, [AgentEvent::Raw("MCP · falhou: docs. Use /mcp".into())]);
        // A resposta dele, sim.
        let (st, out) = feed_into(st, vec![note("Nothing to compact (session too small)")]);
        assert_eq!(st.end, Some(End::Completed));
        assert_eq!(out, [AgentEvent::Raw("Nothing to compact (session too small)".into()), AgentEvent::Done { summary: String::new(), is_error: false }]);
        // O "!" que não rodou não toma o aviso do MCP como o motivo.
        let (st, _) = feed_into(State { shell: Some(3), ..State::default() }, vec![note("mcp: docs ainda conectando"), note(RESUMED)]);
        assert!(st.shell_note.is_none());
        assert!(opening_notice("MCP · x") && opening_notice("mcp desativado: y") && !opening_notice("Already compacted") && !opening_notice("mc"));
    }

    #[test]
    fn what_went_with_the_message_is_shown_once() {
        let echo = "leia @src/a.rs e @log.txt\n\n[image · tela.png]\n\n[shell · git status]\n[arquivo · src/a.rs · 1,2 KB]\n[arquivo · log.txt · 256,0 KB · truncado]";
        assert_eq!(
            echo_attachments(echo).as_deref(),
            Some("Foi junto com a mensagem:\n• a saída de !git status\n• src/a.rs (1,2 KB)\n• log.txt (256,0 KB: cortado, o modelo recebeu só o começo do arquivo)")
        );
        assert_eq!(echo_attachments("só texto\n[nota minha]"), None);
        assert_eq!(echo_attachments(""), None);
        // Só o eco da mensagem que começou a execução; os seguintes confirmam as em trânsito.
        let mut st = State { echo: true, ..State::default() };
        st.steers.push_back("mais".into());
        let (st, out) = feed_into(st, vec![UiEvent::UserMessageAdded { text: echo.into() }, UiEvent::UserMessageAdded { text: "mais".into() }]);
        assert!(!st.echo);
        assert!(matches!(&out[0], AgentEvent::Raw(t) if t.starts_with("Foi junto com a mensagem:")), "{out:?}");
        assert_eq!(out[1], AgentEvent::Steered("mais".into()));
        let (_, out) = feed_into(State { echo: true, ..State::default() }, vec![UiEvent::UserMessageAdded { text: "oi".into() }]);
        assert!(out.is_empty());
    }

    #[test]
    fn a_new_thinking_cycle_is_a_new_block() {
        let delta = |t: &str| UiEvent::ThinkingDelta { text: t.into() };
        let (st, out) = feed(vec![delta("vou editar"), delta(" o arquivo"), UiEvent::ThinkingEnded, delta("  "), delta("Preciso corrigir"), delta(" o JSON")]);
        assert!(!st.thinking_ended);
        assert_eq!(out, [AgentEvent::ThinkingDelta("vou editar".into()), AgentEvent::ThinkingDelta(" o arquivo".into()), AgentEvent::Thinking("Preciso corrigir".into()), AgentEvent::ThinkingDelta(" o JSON".into())]);
    }

    #[test]
    fn finished_jobs_stay_listed_with_how_they_ended_while_the_engine_lives() {
        let done = |id: &str, state: &str, exit| ShellJobInfo { exit_code: exit, ..job(id, state) };
        let mut e = HostEntry { tx: Some(channel::<HostMsg>().0), cwd: PathBuf::from("/teste-jobs-terminados"), session: Some("s-fim".into()), ..HostEntry::default() };
        let mut list = vec![done("job_1", "completed", Some(0)), done("job_2", "failed", Some(2)), job("job_3", "running")];
        list.extend((4..30).map(|i| done(&format!("job_{i}"), "cancelled", None)));
        note_jobs(&mut e, &list);
        assert_eq!(e.jobs, 1, "só os que rodam contam");
        assert_eq!(e.job_done.len(), JOB_HISTORY);
        assert_eq!(e.job_done[0].id, "job_29", "o mais recente primeiro");
        assert_eq!(job_outcome(&done("a", "failed", Some(2))), "falhou · exit 2");
        assert_eq!(job_outcome(&done("a", "completed", Some(0))), "concluído");
        assert_eq!(job_outcome(&done("a", "lost", None)), "perdido");
        // Pela conversa: os que rodam numa lista, os que terminaram em outra.
        note_jobs(&mut e, &[done("job_1", "completed", Some(0)), done("job_2", "failed", Some(2)), job("job_3", "running")]);
        let id = u64::MAX - 1500;
        // Com a contagem em dia: sem ela, `jobs` desiste antes de olhar (e o teste só passava
        // quando outro deixava o contador ligado).
        {
            let mut pool = lock(&POOL);
            pool.insert(id, e);
            recount_jobs(&pool);
        }
        let cwd = Path::new("/teste-jobs-terminados");
        assert_eq!(jobs(cwd, "s-fim").iter().map(|j| (j.id.as_str(), j.outcome.clone())).collect::<Vec<_>>(), [("job_3", None)]);
        let finished = finished_jobs(cwd, "s-fim");
        assert_eq!(finished.iter().map(|j| (j.id.as_str(), j.outcome.as_deref())).collect::<Vec<_>>(), [("job_2", Some("falhou · exit 2")), ("job_1", Some("concluído"))]);
        assert_eq!(finished[0].elapsed_s, 2);
        assert!(finished_jobs(cwd, "outra").is_empty());
        let mut pool = lock(&POOL);
        pool.remove(&id);
        recount_jobs(&pool);
    }

    #[test]
    fn a_login_change_retires_only_the_engines_of_that_provider() {
        let base = u64::MAX - 1600;
        let entry = |provider: &str, jobs: usize, idle: bool| {
            let mut r = req(None, Autonomy::Full, "", "");
            r.provider = provider.into();
            HostEntry { tx: Some(channel::<HostMsg>().0), key: EngineKey::of(&r), cwd: PathBuf::from("/teste-login-provedor"), idle_since: idle.then(Instant::now), jobs, ..HostEntry::default() }
        };
        {
            let mut pool = lock(&POOL);
            pool.insert(base, entry("opencode-go", 1, true));
            pool.insert(base + 1, entry("opencode-go", 0, true));
            pool.insert(base + 2, entry("anthropic", 1, true));
            pool.insert(base + 3, entry("", 0, true));
            pool.insert(base + 4, entry("anthropic", 1, false));
        }
        retire_idle_engines("opencode-go");
        {
            let pool = lock(&POOL);
            assert!(pool[&base].tx.is_some() && pool[&base].stale && pool[&base].relogin, "com job: fica, marcado");
            assert!(pool[&(base + 1)].tx.is_none(), "parado e sem job: fecha");
            assert!(pool[&(base + 2)].tx.is_some() && !pool[&(base + 2)].stale, "outro provedor segue");
            assert!(pool[&(base + 3)].tx.is_none(), "o que abriu sem provedor fecha");
            // A chave de API trocada: o motor do job não atende mais mensagens; o do OAuth relê o login.
            assert!(keeps_old_key(&pool[&base]));
            let key = pool[&base].key.clone();
            assert!(!serves_prompt(&pool[&base], &key, pool[&base].config));
        }
        retire_idle_engines("anthropic");
        let mut pool = lock(&POOL);
        assert!(pool[&(base + 4)].relogin && !keeps_old_key(&pool[&(base + 4)]), "login OAuth: o motor segue");
        let e = pool.get_mut(&(base + 4)).unwrap();
        let key = e.key.clone();
        assert!(serves_prompt(e, &key, e.config));
        // Aberto sem login: só um motor novo atende.
        e.no_login = true;
        assert!(!serves_prompt(e, &key, e.config));
        e.no_login = false;
        // O slim.toml mudou: com job rodando o motor fica; sem job, abre outro.
        let other = ConfigStamp([Some((SystemTime::UNIX_EPOCH, 9)), None]);
        assert!(serves_prompt(e, &key, other));
        e.jobs = 0;
        assert!(!serves_prompt(e, &key, other));
        let mut other_key = key.clone();
        other_key.model = "outro".into();
        assert!(!serves_prompt(e, &other_key, e.config));
        drop(pool);
        lock(&POOL).retain(|k, _| *k < base || *k > base + 4);
    }

    #[test]
    fn images_and_project_files_are_attachments_that_wait_for_a_new_reply() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-anexo-steer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("tela.png"), b"png").unwrap();
        std::fs::write(dir.join("src/a.rs"), b"fn main() {}").unwrap();
        assert!(carries_attachments(&dir, "veja @tela.png"));
        assert!(carries_attachments(&dir, "leia @src/a.rs"));
        let outside = std::env::temp_dir().join(format!("slim-desktop-anexo-fora-{}.png", std::process::id()));
        std::fs::write(&outside, b"png").unwrap();
        assert!(carries_attachments(&dir, &format!("@{}", outside.display())), "imagem colada fora do projeto");
        for plain in ["oi", "@todos olhem", "mail@x.png", "@nada.rs"] {
            assert!(!carries_attachments(&dir, plain), "{plain}");
        }
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Provedor de mentira: responde a cada pedido com um texto fixo em SSE e guarda os corpos.
    fn fake_provider(stop: Arc<AtomicBool>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/v1/chat/completions", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            while !stop.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                // Curto: a conexão de aquecimento do Slim fica aberta sem pedir nada.
                stream.set_read_timeout(Some(Duration::from_millis(250))).unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let body = loop {
                    // Conexão aberta só para aquecer (sem pedido) fecha ou cala: ignora.
                    match stream.read(&mut chunk) {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => break None,
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let Some(head_end) = text.find("\r\n\r\n") else { continue };
                    let len = text[..head_end]
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                        .unwrap_or(0);
                    if buf.len() >= head_end + 4 + len {
                        break Some(String::from_utf8_lossy(&buf[head_end + 4..]).into_owned());
                    }
                };
                let Some(body) = body else { continue };
                // "demora" no pedido: o provedor fica calado, para o teste de parada.
                if body.contains("demora") {
                    let deadline = Instant::now() + Duration::from_secs(20);
                    while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                // "use o quadro": a primeira resposta chama a ferramenta do quadro; depois do
                // resultado dela, o texto de sempre.
                let tool_turn = body.contains("use o quadro") && !body.contains("\"role\":\"tool\"");
                bodies.push(body);
                let payload = if tool_turn {
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"mcp__slim_swarm__board_post\",\"arguments\":\"{\\\"text\\\":\\\"@coordinator feito pelo Slim\\\"}\"}}]}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"
                } else {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Olá do Slim\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n"
                };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len());
            }
            bodies
        });
        (endpoint, handle)
    }

    fn turn(dir: &Path, resume: Option<&str>, prompt: &str) -> Vec<AgentEvent> {
        let mut r = req(resume, Autonomy::ReadOnly, "", prompt);
        r.cwd = dir.to_path_buf();
        run_to_end(r)
    }

    fn run_to_end(r: RunRequest) -> Vec<AgentEvent> {
        collect(spawn(r))
    }

    fn collect(handle: RunHandle) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        loop {
            let ev = handle.rx.recv_timeout(Duration::from_secs(30)).expect("o Slim respondeu a tempo");
            let last = matches!(ev, AgentEvent::Exited { .. });
            if ev != AgentEvent::Beat && !matches!(ev, AgentEvent::Activity(_) | AgentEvent::Context { .. }) {
                events.push(ev);
            }
            if last {
                return events;
            }
        }
    }

    fn session_of(events: &[AgentEvent]) -> String {
        events.iter().find_map(|e| if let AgentEvent::SessionId(id) = e { Some(id.clone()) } else { None }).expect("sessão criada")
    }

    fn board_files() -> usize {
        let prefix = format!("slim-desktop-swarm-{}-", std::process::id());
        std::fs::read_dir(std::env::temp_dir()).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)).count()
    }

    /// Roda em processo próprio, chamado por `native_run_streams_persists_and_resumes`: o Slim lê
    /// provedor, chave e configuração do ambiente, que não pode ser trocado com outros testes rodando.
    #[test]
    #[ignore = "processo filho do teste native_run_streams_persists_and_resumes"]
    fn e2e_child() {
        let dir = PathBuf::from(std::env::var_os("SLIM_DESKTOP_SLIM_E2E_DIR").expect("chamado pelo teste pai"));
        let first = turn(&dir, None, "primeira pergunta");
        let id = session_of(&first);
        let text: String = first.iter().filter_map(|e| if let AgentEvent::TextDelta(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Olá do Slim", "{first:?}");
        assert!(first.contains(&AgentEvent::Done { summary: "10 tokens de entrada, 2 de saída".into(), is_error: false }), "{first:?}");
        assert_eq!(first.last(), Some(&AgentEvent::Exited { code: Some(0), stderr_tail: String::new() }));
        assert!(session_path(&dir, &id).unwrap().is_file());
        let started = ENGINES_STARTED.load(Ordering::Relaxed);

        // A segunda mensagem vai para o motor vivo da conversa (nenhum motor novo).
        let second = turn(&dir, Some(&id), "segunda pergunta");
        assert!(second.contains(&AgentEvent::SessionId(id.clone())), "{second:?}");
        assert!(second.iter().any(|e| matches!(e, AgentEvent::Done { is_error: false, .. })), "{second:?}");
        assert_eq!(ENGINES_STARTED.load(Ordering::Relaxed), started, "a segunda mensagem reaproveita o motor");
        // Com outro modelo, o motor antigo fecha e um novo retoma o mesmo arquivo.
        let mut other = req(Some(&id), Autonomy::Full, "modelo-de-teste", "terceira pergunta");
        other.cwd = dir.clone();
        let third = run_to_end(other);
        assert!(third.iter().any(|e| matches!(e, AgentEvent::Done { is_error: false, .. })), "{third:?}");
        assert_eq!(ENGINES_STARTED.load(Ordering::Relaxed), started + 1);
        assert_eq!(lock(&POOL).values().filter(|e| e.session.as_deref() == Some(id.as_str())).count(), 1, "um motor por conversa");

        // O caminho do terminal (PreparePrompt): o `@arquivo` do projeto vai anexado pelo Slim, a
        // imagem vai como imagem e o modo muda antes da mensagem, no mesmo motor.
        std::fs::write(dir.join("notas.txt"), "conteúdo das notas do projeto").unwrap();
        std::fs::write(dir.join("tela.png"), b"\x89PNG-teste").unwrap();
        let on_id = |autonomy, prompt: &str| {
            let mut r = req(Some(&id), autonomy, "modelo-de-teste", prompt);
            r.cwd = dir.clone();
            r
        };
        let done = |events: &[AgentEvent]| events.iter().any(|e| matches!(e, AgentEvent::Done { is_error: false, .. }));
        let fourth = run_to_end(on_id(Autonomy::ReadOnly, "quarta pergunta @notas.txt @tela.png"));
        assert!(done(&fourth), "{fourth:?}");
        assert_eq!(ENGINES_STARTED.load(Ordering::Relaxed), started + 1, "o modo e os anexos não abrem outro motor");
        // O "!" da pessoa roda no shell do projeto (no automático) e a saída vai com a mensagem seguinte.
        let shell = collect(user_shell(on_id(Autonomy::Full, ""), "echo saida-$((40+2))".into()));
        assert!(shell.iter().any(|e| matches!(e, AgentEvent::ToolStart { name, .. } if name == "shell")), "{shell:?}");
        assert!(done(&shell), "{shell:?}");
        let fifth = run_to_end(on_id(Autonomy::Full, "quinta pergunta"));
        assert!(done(&fifth), "{fifth:?}");
        // `/compact` com o motor fechado: abre um que retoma a sessão e compacta nele.
        close_engine(&dir, &id);
        let compacted = collect(compact(on_id(Autonomy::Full, ""), String::new()));
        assert!(compacted.contains(&AgentEvent::SessionId(id.clone())) && done(&compacted), "{compacted:?}");
        // Termina com a resposta do /compact, não com a confirmação da retomada.
        assert!(
            compacted.iter().any(|e| matches!(e, AgentEvent::Raw(t) if t.starts_with("O Slim resumiu") || t == "Nothing to compact (session too small)" || t == "Already compacted")),
            "{compacted:?}"
        );
        assert!(!compacted.iter().any(|e| matches!(e, AgentEvent::Raw(t) | AgentEvent::Error(t) if t == RESUMED)), "{compacted:?}");
        let gone = |sid: &str| {
            let until = Instant::now() + Duration::from_secs(10);
            while lock(&POOL).values().any(|e| e.session.as_deref() == Some(sid)) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            !lock(&POOL).values().any(|e| e.session.as_deref() == Some(sid))
        };
        let wait_for = |what: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_secs(15);
            while !what() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            what()
        };

        // `/mcp` com o motor fechado: abre um que retoma a sessão, e a lista chega como aviso.
        close_engine(&dir, &id);
        assert!(gone(&id), "o motor fechou");
        mcp(on_id(Autonomy::Full, ""), "/mcp").unwrap();
        let listed = || lock(&NOTICES).iter().any(|(cwd, sid, n)| cwd == &dir && sid == &id && matches!(n, Notice::Text { text, is_error: false } if text.starts_with("Nenhum servidor MCP")));
        assert!(wait_for(&listed), "{:?}", lock(&NOTICES).iter().map(|(_, _, n)| format!("{n:?}")).collect::<Vec<_>>());
        // A conversa foi para Planejar com o motor parado; um `!&` dela no automático passa o motor
        // para o automático antes (o Slim só roda comando em segundo plano nele).
        assert!(set_mode(&dir, &id, OperatingMode::Plan));
        background_shell(on_id(Autonomy::Full, ""), "sleep 8".into());
        assert!(wait_for(&|| jobs(&dir, &id).len() == 1), "o comando em segundo plano rodou: {:?}", lock(&NOTICES).iter().map(|(_, _, n)| format!("{n:?}")).collect::<Vec<_>>());
        assert!(running_jobs() >= 1);
        assert_eq!(ENGINES_STARTED.load(Ordering::Relaxed), started + 3, "o `!&` foi para o motor aberto pelo `/mcp`");
        assert!(!lock(&NOTICES).iter().any(|(_, _, n)| matches!(n, Notice::Text { text, .. } if text == RESUMED)), "a confirmação da retomada não vira aviso");

        // A sessão ficou com o fim cortado (o app fechou no meio de uma gravação): o Slim não
        // retoma sem o `--recover`; a conversa recebe o pedido e, recuperada, continua.
        close_engine(&dir, &id);
        assert!(gone(&id), "o motor fechou");
        let file = session_path(&dir, &id).unwrap();
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
            f.write_all(br#"{"type":"entry","seq":"#).unwrap();
        }
        // Um /compact com o motor fechado não segue numa sessão nova: recusa, pede a recuperação e fecha.
        let torn_compact = collect(compact(on_id(Autonomy::Full, ""), String::new()));
        assert!(torn_compact.contains(&AgentEvent::NeedsRecovery(Recovery::Repair)), "{torn_compact:?}");
        assert!(torn_compact.iter().any(|e| matches!(e, AgentEvent::Error(m) if m.starts_with("O Slim não retomou a sessão"))), "{torn_compact:?}");
        assert!(!done(&torn_compact) && !torn_compact.iter().any(|e| matches!(e, AgentEvent::SessionId(s) if s != &id)), "{torn_compact:?}");
        assert!(gone(&id), "o motor da retomada recusada fechou");
        let torn = turn(&dir, Some(&id), "sexta pergunta");
        assert!(torn.contains(&AgentEvent::NeedsRecovery(Recovery::Repair)), "{torn:?}");
        assert!(torn.iter().any(|e| matches!(e, AgentEvent::Error(m) if recovery_needed(m) == Some(Recovery::Repair))), "{torn:?}");
        recover_session(&dir, &id, false).unwrap();
        assert!(slim_core::session::preflight_session(&file).unwrap().can_resume_v2());
        let healed = turn(&dir, Some(&id), "sexta pergunta");
        assert!(done(&healed) && !healed.iter().any(|e| matches!(e, AgentEvent::NeedsRecovery(_))), "{healed:?}");

        // Agente de swarm (só leitura, como um verificador): o Slim recebe o servidor do quadro
        // de verdade só neste motor, roda no automático e a ferramenta chega ao quadro.
        let swarm = dir.join("swarm");
        std::fs::create_dir_all(&swarm).unwrap();
        let add = |n: u64, name: &str, role: &str| serde_json::json!({"n": n, "from": "app", "at_ms": 1, "kind": "control", "control": {"op": "add", "member": {"name": name, "role": role, "created_by": "app"}}}).to_string();
        std::fs::write(swarm.join("board.jsonl"), format!("{}\n{}\n", add(1, "coordinator", "coordinator"), add(2, "backend", "worker"))).unwrap();
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut r = req(None, Autonomy::ReadOnly, "", "use o quadro");
        r.cwd = dir.clone();
        r.swarm = Some(SwarmRun { system_prompt: "Your name on the board is @backend.".into(), ..board(&exe, &["slim::tests::board_server_child", "--exact", "--ignored", "--nocapture", "-q", &swarm.to_string_lossy(), "backend"]) });
        let events = run_to_end(r);
        let tool_end = events.iter().find_map(|e| if let AgentEvent::ToolEnd { output, is_error, .. } = e { Some((output.clone(), *is_error)) } else { None });
        assert!(matches!(&tool_end, Some((out, false)) if out.contains("Posted #3")), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolStart { name, .. } if name == "mcp__slim_swarm__board_post")), "{events:?}");
        let last = std::fs::read_to_string(swarm.join("board.jsonl")).unwrap().lines().last().unwrap().to_string();
        let last: serde_json::Value = serde_json::from_str(&last).unwrap();
        assert_eq!((last["from"].as_str(), last["text"].as_str()), (Some("backend"), Some("@coordinator feito pelo Slim")), "{last}");
        // MCP roda 100% in-process sem escrever arquivos --mcp-config temporários no disco.
        assert_eq!(board_files(), 0, "MCP do swarm não cria arquivo temporário");
        let member = session_of(&events);
        close_engine(&dir, &member);

        // Parar no meio: o Slim cancela o turno e a conversa registra a interrupção.
        let mut slow = req(None, Autonomy::ReadOnly, "", "demora");
        slow.cwd = dir.clone();
        let handle = spawn(slow);
        let wait = |h: &RunHandle| h.rx.recv_timeout(Duration::from_secs(30)).expect("o Slim respondeu a tempo");
        while wait(&handle) != AgentEvent::Beat {}
        let asked = Instant::now();
        handle.stop();
        let end = loop {
            let ev = wait(&handle);
            if matches!(ev, AgentEvent::Exited { .. }) {
                break ev;
            }
        };
        assert_eq!(end, AgentEvent::Exited { code: None, stderr_tail: String::new() });
        assert!(asked.elapsed() < STOP_GRACE + Duration::from_secs(2), "parou em {:?}", asked.elapsed());

        let missing = turn(&dir, Some("nao-existe"), "x");
        assert!(matches!(&missing[0], AgentEvent::Error(m) if m.starts_with("O Slim não iniciou")), "{missing:?}");
        assert_eq!(missing.len(), 2);

        // Fechar o app fecha todos os motores que sobraram.
        assert!(!lock(&POOL).is_empty());
        shutdown_engines(Instant::now() + Duration::from_secs(10));
        assert!(lock(&POOL).is_empty(), "todos os motores fecharam");
    }

    /// O servidor do quadro de verdade, chamado pelo Slim no teste acima: este binário de teste
    /// faz o papel do `slim-desktop --swarm-mcp <pasta> <agente>` (a pasta e o agente vêm por último
    /// na linha de comando; as linhas que o executor de testes escreve o Slim ignora).
    #[test]
    #[ignore = "servidor MCP do teste native_run_streams_persists_and_resumes"]
    fn board_server_child() {
        let args: Vec<String> = std::env::args().collect();
        let [.., dir, member] = args.as_slice() else { panic!("chamado pelo Slim") };
        let mut tools = crate::swarm::tools::MemberTools::open(PathBuf::from(dir), member);
        crate::swarm::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), &mut tools).unwrap();
    }

    #[test]
    fn native_run_streams_persists_and_resumes() {
        let dir = std::env::temp_dir().join(format!("slim-desktop-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("projeto");
        std::fs::create_dir_all(&work).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (endpoint, server) = fake_provider(stop.clone());
        // Nada do Slim de verdade entra: pasta pessoal, login e configuração apontam para a pasta de teste.
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["slim::tests::e2e_child", "--exact", "--ignored", "--nocapture"])
            .env("SLIM_DESKTOP_SLIM_E2E_DIR", work.canonicalize().unwrap())
            .env("HOME", &dir)
            .env("SLIM_AUTH_FILE", dir.join("auth.json"))
            .env("SLIM_CONFIG_FILE", dir.join("slim.toml"))
            .env("SLIM_PROVIDER", "openai-compatible")
            .env("SLIM_ENDPOINT", &endpoint)
            .env("SLIM_API_KEY", "chave-de-teste")
            .env("SLIM_MODEL", "modelo-de-teste")
            .env("SLIM_CONTEXT_WINDOW_TOKENS", "100000")
            .output()
            .unwrap();
        stop.store(true, Ordering::Release);
        let bodies = server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let resumed = bodies.iter().find(|b| b.contains("segunda pergunta")).expect("segundo pedido chegou ao provedor");
        assert!(resumed.contains("primeira pergunta") && resumed.contains("Olá do Slim"), "o motor vivo levou o histórico: {resumed}");
        let reopened = bodies.iter().find(|b| b.contains("terceira pergunta")).expect("terceiro pedido chegou ao provedor");
        assert!(reopened.contains("primeira pergunta") && reopened.contains("segunda pergunta"), "o motor novo retomou o arquivo da sessão: {reopened}");
        let attached = bodies.iter().find(|b| b.contains("quarta pergunta")).expect("quarto pedido chegou ao provedor");
        assert!(attached.contains("conteúdo das notas do projeto"), "o Slim anexou o arquivo do projeto: {attached}");
        assert!(attached.contains("data:image/png;base64,") && attached.contains("[imagem: tela.png]"), "a imagem foi como imagem: {attached}");
        let after_shell = bodies.iter().find(|b| b.contains("quinta pergunta")).expect("quinto pedido chegou ao provedor");
        assert!(after_shell.contains("saida-42"), "a saída do ! foi com a mensagem seguinte: {after_shell}");
        let healed = bodies.iter().find(|b| b.contains("sexta pergunta")).expect("a sessão recuperada chegou ao provedor");
        assert!(healed.contains("Olá do Slim"), "a recuperação manteve a conversa: {healed}");
    }

    #[test]
    fn job_completed_toasts_are_omitted_and_thinking_started_updates_activity() {
        assert!(is_job_completed_toast("shell-4 · concluído · 751ms"));
        assert!(!is_job_completed_toast("shell-4 · falhou · exit 2 · 420ms"));
        assert!(!is_job_completed_toast("Outro aviso normal"));

        let mut st = State::default();
        let mut out = Vec::new();
        project(UiEvent::Notification { message: "shell-4 · concluído · 751ms".into() }, &mut st, &mut out);
        assert!(out.is_empty(), "aviso repetitivo de shell concluído não entra na conversa: {out:?}");
        project(UiEvent::ThinkingStarted, &mut st, &mut out);
        assert!(out.contains(&AgentEvent::Activity("Pensando".into())));
    }

    #[test]
    fn done_signal_wakes_immediately_without_polling() {
        let sig = DoneSignal::new();
        let tx = sig.clone();
        let t0 = Instant::now();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            tx.mark_done();
        });
        assert!(sig.wait_timeout(Duration::from_secs(2)));
        assert!(t0.elapsed() < Duration::from_millis(100), "levou {:?}", t0.elapsed());
        assert!(sig.is_done());
        h.join().unwrap();
    }

    #[test]
    fn coalesce_deltas_merges_adjacent_deltas_and_preserves_event_order() {
        let mut out = vec![
            AgentEvent::TextDelta("Olá ".into()),
            AgentEvent::TextDelta("mundo".into()),
            AgentEvent::Beat,
            AgentEvent::ThinkingDelta("a".into()),
            AgentEvent::ThinkingDelta("b".into()),
            AgentEvent::ToolStart { id: "1".into(), name: "read".into(), input: "x".into() },
            AgentEvent::TextDelta("fim".into()),
        ];
        coalesce_deltas(&mut out);
        assert_eq!(
            out,
            vec![
                AgentEvent::TextDelta("Olá mundo".into()),
                AgentEvent::Beat,
                AgentEvent::ThinkingDelta("ab".into()),
                AgentEvent::ToolStart { id: "1".into(), name: "read".into(), input: "x".into() },
                AgentEvent::TextDelta("fim".into()),
            ]
        );
    }

    #[test]
    fn live_model_command_covers_all_providers_including_anthropic_and_defaults() {
        use slim_core::provider as sp;
        assert!(matches!(live_model_command("anthropic", "claude-sonnet-4-6", "high"), Some(UiCommand::SetAnthropicModel { .. })));
        assert!(matches!(live_model_command("anthropic", "", "high"), Some(UiCommand::SetAnthropicModel { .. })));
        assert!(matches!(live_model_command("openai-codex", "gpt-5.6-luna", "high"), Some(UiCommand::SetModel { .. })));
        assert!(matches!(live_model_command("openai-codex", "", "high"), Some(UiCommand::SetModel { .. })));
        assert!(matches!(live_model_command("opencode-go", sp::OPENCODE_GO_DEFAULT_MODEL, ""), Some(UiCommand::SetOpenCodeModel { .. })));
        assert!(matches!(live_model_command("opencode-zen", sp::OPENCODE_ZEN_DEFAULT_MODEL, ""), Some(UiCommand::SetZenModel { .. })));
        assert!(matches!(live_model_command("clinepass", sp::CLINEPASS_DEFAULT_MODEL, ""), Some(UiCommand::SetClinePassModel { .. })));
        assert!(matches!(live_model_command("command-code", sp::COMMANDCODE_DEFAULT_MODEL, ""), Some(UiCommand::SetCommandCodeModel { .. })));
        assert!(matches!(live_model_command("xai", sp::XAI_DEFAULT_MODEL, ""), Some(UiCommand::SetXaiModel { .. })));
        assert!(matches!(live_model_command("open-design", sp::OPEN_DESIGN_DEFAULT_MODEL, ""), Some(UiCommand::SetOpenDesignModel { .. })));
        assert!(matches!(live_model_command("devin", sp::DEVIN_DEFAULT_MODEL, ""), Some(UiCommand::SetDevinModel { .. })));
        assert!(live_model_command("", "gpt-5.6-luna", "high").is_none());
    }

    #[test]
    fn can_live_switch_model_allows_cross_provider_anthropic_and_thinking_toggle() {
        let cfg = ConfigStamp::default();
        let entry = HostEntry {
            key: EngineKey {
                provider: "anthropic".into(),
                model: "claude-opus-4-7".into(),
                effort: "high".into(),
                board: None,
                thinking: true,
            },
            config: cfg,
            ..HostEntry::default()
        };
        let to_codex = EngineKey {
            provider: "openai-codex".into(),
            model: "gpt-5.6-luna".into(),
            effort: "high".into(),
            board: None,
            thinking: true,
        };
        let to_anthropic_low = EngineKey {
            provider: "anthropic".into(),
            model: "claude-opus-4-7".into(),
            effort: "low".into(),
            board: None,
            thinking: false,
        };
        assert!(can_live_switch_model(&entry, &to_codex, cfg));
        assert!(can_live_switch_model(&entry, &to_anthropic_low, cfg));
    }

    #[test]
    fn jobs_snapshot_returns_empty_fast_when_no_jobs_present() {
        let (running, done) = jobs_snapshot(Path::new("/nao-existe-snapshot"), "sessao-inexistente");
        assert!(running.is_empty() && done.is_empty());
    }

    #[test]
    fn done_summary_and_compaction_notice_surface_cache_and_token_deltas() {
        let mut st = State::default();
        st.tokens = (100_000, 2_000);
        st.cache_read = 85_000;
        assert_eq!(done_summary(&st), "100.000 tokens de entrada, 2.000 de saída · 85% cache");
        let mut out = Vec::new();
        project(
            UiEvent::CompactionState {
                state: slim_core::context::CompactionStatus::Applied,
                reason: slim_core::context::CompactionReason::Threshold,
                tokens_before: 184_000,
                tokens_after: 22_000,
                duration_ms: 1_800,
            },
            &mut st,
            &mut out,
        );
        project(UiEvent::CompactionCompleted, &mut st, &mut out);
        assert_eq!(
            out,
            vec![AgentEvent::Raw(
                "O Slim resumiu a conversa para caber no contexto (184.000 → 22.000 tokens · 1.8s).".into()
            )]
        );
        let mut filtered_out = Vec::new();
        project(
            UiEvent::RunStopped {
                run_id: 1,
                message: "Provider safety filter refused to respond to this conversation context.".into(),
            },
            &mut st,
            &mut filtered_out,
        );
        assert!(matches!(
            filtered_out.as_slice(),
            [AgentEvent::Error(msg)] if msg.contains("filtro de segurança deste modelo")
        ));
    }

    #[test]
    fn fast_speculative_compaction_reports_instant_notice() {
        let mut st = State::default();
        let mut out = Vec::new();
        project(
            UiEvent::CompactionState {
                state: slim_core::context::CompactionStatus::Applied,
                reason: slim_core::context::CompactionReason::Manual,
                tokens_before: 184_000,
                tokens_after: 22_000,
                duration_ms: 4,
            },
            &mut st,
            &mut out,
        );
        project(UiEvent::CompactionCompleted, &mut st, &mut out);
        assert_eq!(
            out,
            vec![AgentEvent::Raw(
                "O Slim resumiu a conversa instantaneamente (184.000 → 22.000 tokens).".into()
            )]
        );
    }
}
