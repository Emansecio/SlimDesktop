//! Harness nativo: o Slim roda dentro do processo do Slim Desktop, sem CLI nem processo filho.
//! Usa a mesma inicialização do Slim no terminal (config, login guardado com renovação de
//! OAuth, sessões duráveis em `.slim/sessions`) e traduz os eventos dele para a conversa.

use crate::agent::{AgentEvent, AgentKind, AskKind, Autonomy, MAX_TOOL_OUTPUT, Reply, RunHandle, RunRequest, STOP_GRACE, SwarmRun, clip, int_br};
use slim_tui::api::{UiChannels, UiCommand, UiEvent};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Espera por eventos do Slim; também é o atraso máximo para notar um pedido de parada.
const POLL: Duration = Duration::from_millis(20);
/// Depois de recusar a mensagem, o Slim explica o motivo logo em seguida; espera-se isto por ele.
const REFUSAL_WAIT: Duration = Duration::from_millis(500);

enum Ctl {
    Cancel,
    Shutdown,
    /// A pessoa respondeu a um pedido (id do pedido).
    Reply(String, Reply),
}

/// O que a interface pode pedir a uma execução nativa.
pub struct Control {
    tx: Sender<Ctl>,
    done: Arc<AtomicBool>,
}

impl Control {
    /// Interrompe a execução em curso (o Slim fecha o turno e guarda a sessão).
    pub fn cancel(&self) {
        let _ = self.tx.send(Ctl::Cancel);
    }

    /// Ao fechar o app: interrompe e desliga o motor.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Ctl::Shutdown);
    }

    /// Entrega a resposta da pessoa a um pedido em aberto.
    pub fn reply(&self, id: &str, reply: Reply) -> bool {
        !self.is_done() && self.tx.send(Ctl::Reply(id.to_string(), reply)).is_ok()
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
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

/// O texto que o agente recebe. As instruções do papel de um agente de swarm abrem a primeira
/// mensagem da conversa (nas seguintes a conversa retomada já as tem).
pub fn prompt_text(req: &RunRequest) -> String {
    let Some(sw) = &req.swarm else { return req.prompt.clone() };
    let mut out = String::new();
    if req.resume.is_none() && !sw.system_prompt.is_empty() {
        out.push_str(&sw.system_prompt);
        out.push_str("\n\n---\n\n");
    }
    if req.autonomy == Autonomy::ReadOnly {
        out.push_str(SWARM_READ_ONLY);
        out.push_str("\n\n");
    }
    out.push_str(&req.prompt);
    out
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

/// Arquivo do `--mcp-config` de uma execução; apagado quando ela acaba.
struct McpFile(PathBuf);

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

impl Drop for McpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Opções do Slim para uma mensagem. O valor de `--prompt` nunca é lido como opção.
/// `mcp_config`: o arquivo com o servidor do quadro (agentes de swarm).
pub fn build_args(req: &RunRequest, mcp_config: Option<&Path>) -> Result<Vec<String>, String> {
    let mut a = vec!["--prompt".to_string(), prompt_text(req)];
    // O Slim tem dois níveis: só leitura ou automático (edita e roda comandos). Agente de swarm
    // fica no automático (ver `SWARM_READ_ONLY`).
    if req.autonomy == Autonomy::ReadOnly && req.swarm.is_none() {
        a.push("--read-only".into());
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
    if let Some(id) = &req.resume {
        let path = session_path(&req.cwd, id).ok_or_else(|| format!("id de sessão do Slim inválido: {id}"))?;
        a.push("--resume".into());
        a.push(path.to_string_lossy().into_owned());
    }
    // Somado aos servidores que a pessoa já tem, só nesta execução.
    if let Some(path) = mcp_config {
        a.push("--mcp-config".into());
        a.push(path.to_string_lossy().into_owned());
    }
    Ok(a)
}

pub fn spawn(req: RunRequest) -> RunHandle {
    let (tx, rx) = channel();
    let (ctl_tx, ctl_rx) = channel();
    let done = Arc::new(AtomicBool::new(false));
    let control = Control { tx: ctl_tx, done: done.clone() };
    // Tudo o que pode demorar (ler config, login, sessão) fica fora da thread da interface.
    let worker = std::thread::Builder::new().name("slim-desktop-motor".into()).spawn({
        let tx = tx.clone();
        move || {
            if req.kind == AgentKind::Mock { mock(&req, &tx) } else { run(req, &tx, &ctl_rx) }
            done.store(true, Ordering::Release);
        }
    });
    if let Err(e) = worker {
        control.done.store(true, Ordering::Release);
        let _ = tx.send(AgentEvent::Error(format!("Não consegui iniciar o Slim: {e}")));
        let _ = tx.send(AgentEvent::Exited { code: Some(0), stderr_tail: String::new() });
        crate::agent::wake();
    }
    RunHandle::new(rx, control)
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
    let done = Arc::new(AtomicBool::new(false));
    let control = Control { tx: ctl_tx, done: done.clone() };
    std::thread::Builder::new().name("slim-desktop-calado".into()).spawn(move || {
        let _ = ctl_rx.recv_timeout(Duration::from_secs(seconds.into()));
        done.store(true, Ordering::Release);
    })?;
    Ok(RunHandle::new(rx, control))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Default)]
struct State {
    running: bool,
    /// Saída final de cada ferramenta, guardada até o fim dela.
    outputs: HashMap<String, String>,
    /// O Slim devolveu a mensagem sem iniciar; o motivo chega no aviso seguinte.
    refused: Option<Instant>,
    /// Pedidos esperando a pessoa: id mostrado → (id do Slim, tipo, opções).
    asks: HashMap<String, (slim_tui::api::InteractionRequestId, AskKind, Vec<String>)>,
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
}

/// Fim da linha "Concluído": os tokens da mensagem, no formato que `session_tokens` lê.
fn done_summary(st: &State) -> String {
    match st.tokens {
        (0, 0) => String::new(),
        (i, o) => format!("{} tokens de entrada, {} de saída", int_br(i), int_br(o)),
    }
}

fn fail(st: &mut State, out: &mut Vec<AgentEvent>, message: String) {
    out.push(AgentEvent::Error(message));
    st.end = Some(End::Failed);
}

/// Traduz um evento do Slim em eventos da conversa.
fn project(ev: UiEvent, st: &mut State, out: &mut Vec<AgentEvent>) {
    match ev {
        UiEvent::SessionSnapshot { session_id, .. } | UiEvent::SessionRestored { session_id, .. } => {
            out.push(AgentEvent::SessionId(session_id.0.to_string()));
        }
        UiEvent::RunStarted { .. } | UiEvent::PromptRunStarted { .. } => {
            st.running = true;
            st.refused = None;
            out.push(AgentEvent::Beat);
        }
        UiEvent::AssistantDelta { text } => out.push(AgentEvent::TextDelta(text)),
        UiEvent::ThinkingDelta { text } => out.push(AgentEvent::ThinkingDelta(text)),
        UiEvent::ToolStarted { call_id, name, arguments_summary, .. } if name == "todo" => {
            st.todo_calls.insert(call_id.0.to_string(), arguments_summary);
        }
        UiEvent::ToolStarted { call_id, name, arguments_summary, .. } => {
            out.push(AgentEvent::ToolStart { id: call_id.0.to_string(), name, input: arguments_summary });
        }
        UiEvent::ToolOutput { call_id, output, .. } => {
            st.outputs.insert(call_id.0.to_string(), clip(&output, MAX_TOOL_OUTPUT));
            out.push(AgentEvent::Beat);
        }
        UiEvent::ToolEnded { call_id, name, success, .. } => {
            let id = call_id.0.to_string();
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
        UiEvent::TodoChanged { items } => todo_step(st, out, &items),
        UiEvent::RunCompleted { .. } | UiEvent::PromptRunCompleted { .. } => {
            out.push(AgentEvent::Done { summary: done_summary(st), is_error: false });
            st.end = Some(End::Completed);
        }
        UiEvent::RunStopped { message, .. } | UiEvent::PromptRunStopped { message, .. } => {
            fail(st, out, format!("O Slim parou antes de concluir: {message}"));
        }
        UiEvent::RunCancelled { .. } | UiEvent::PromptRunCancelled { .. } => st.end = Some(End::Cancelled),
        UiEvent::RunFailed { message, .. }
        | UiEvent::PromptRunFailed { message, .. }
        | UiEvent::PromptPreparationFailed { message, .. }
        | UiEvent::FatalError { message, .. } => fail(st, out, message),
        UiEvent::RestoreDraft { .. } if !st.running => st.refused = Some(Instant::now()),
        UiEvent::Notification { message } if st.refused.is_some() => fail(st, out, message),
        UiEvent::Notification { message } => out.push(AgentEvent::Raw(message)),
        UiEvent::RetryScheduled { attempt, limit, wait_ms, reason } => {
            let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
            out.push(AgentEvent::Raw(format!("O provedor falhou{why}; tentativa {attempt} de {limit} em {} s.", wait_ms.div_ceil(1000))));
        }
        UiEvent::CompactionCompleted => out.push(AgentEvent::Raw("O Slim resumiu a conversa para caber no contexto.".into())),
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
        UiEvent::ToolProgress { .. } | UiEvent::ProviderPhaseChanged { .. } | UiEvent::ActivityChanged { .. } | UiEvent::ThinkingStarted => out.push(AgentEvent::Beat),
        _ => {}
    }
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

fn ask(st: &mut State, out: &mut Vec<AgentEvent>, request_id: slim_tui::api::InteractionRequestId, kind: AskKind, text: String, options: Vec<String>) {
    let id = request_id.0.to_string();
    st.asks.insert(id.clone(), (request_id, kind, options.clone()));
    out.push(AgentEvent::Ask { id, kind, text, options });
}

/// Traduz a resposta da pessoa no comando do Slim. Respostas que não cabem no pedido (vazias,
/// opção inexistente) recusam, para o agente não ficar esperando para sempre.
fn answer(st: &mut State, id: &str, r: Reply) -> Option<UiCommand> {
    let (request_id, kind, options) = st.asks.remove(id)?;
    let label = |i: usize, t: String| options.get(i).map(|o| o.lines().next().unwrap_or("").to_string()).filter(|o| !o.is_empty()).unwrap_or(t);
    Some(match (kind, r) {
        (AskKind::Approval, Reply::Approve) => UiCommand::Approve { request_id },
        (AskKind::Question, Reply::Choice(i, t)) if i < options.len() => match slim_core::QuestionAnswer::option(i, label(i, t)) {
            Ok(answer) => UiCommand::AnswerQuestion { request_id, answer },
            Err(_) => UiCommand::Reject { request_id },
        },
        (AskKind::Question, Reply::Text(t)) => match slim_core::QuestionAnswer::custom(t) {
            Ok(answer) => UiCommand::AnswerQuestion { request_id, answer },
            Err(_) => UiCommand::Reject { request_id },
        },
        (AskKind::Input, Reply::Choice(i, t)) => UiCommand::AnswerInput { request_id, answer: label(i, t) },
        (AskKind::Input, Reply::Text(t)) if !t.trim().is_empty() => UiCommand::AnswerInput { request_id, answer: t },
        _ => UiCommand::Reject { request_id },
    })
}

fn run(req: RunRequest, tx: &Sender<AgentEvent>, ctl: &Receiver<Ctl>) {
    let exited = |code| AgentEvent::Exited { code, stderr_tail: String::new() };
    // O arquivo do quadro vive até o fim da função: depois do motor desligado.
    let mcp = match req.swarm.as_ref().map(McpFile::write).transpose() {
        Ok(f) => f,
        Err(e) => {
            let _ = tx.send(AgentEvent::Error(format!("Não consegui preparar o quadro do swarm: {e}")));
            let _ = tx.send(exited(Some(0)));
            return;
        }
    };
    let started = build_args(&req, mcp.as_ref().map(|f| f.0.as_path())).and_then(|args| slim_cli::spawn_embedded_runtime(args, req.cwd.clone()).map_err(|e| e.to_string()));
    let (runtime, channels) = match started {
        Ok(v) => v,
        Err(e) => {
            let _ = tx.send(AgentEvent::Error(format!("O Slim não iniciou: {e}")));
            let _ = tx.send(exited(Some(0)));
            return;
        }
    };
    let end = drive(&channels, tx, ctl);
    if end == End::Cancelled {
        // Quem pediu a parada não espera o desligamento do motor.
        let _ = tx.send(exited(None));
        drop(runtime);
    } else {
        // Desliga antes de avisar: a próxima mensagem reabre o mesmo arquivo de sessão.
        drop(runtime);
        let _ = tx.send(exited(Some(0)));
    }
}

fn drive(ch: &UiChannels, tx: &Sender<AgentEvent>, ctl: &Receiver<Ctl>) -> End {
    let mut st = State::default();
    let mut out = Vec::new();
    let mut reply = Vec::new();
    let mut cancel_at: Option<Instant> = None;
    let mut cancel_sent = false;
    loop {
        loop {
            match ctl.try_recv() {
                Ok(Ctl::Cancel) => {
                    cancel_at.get_or_insert_with(Instant::now);
                }
                Ok(Ctl::Reply(id, r)) => reply.extend(answer(&mut st, &id, r)),
                // Fechar o app ou apagar a sessão (o dono largou a execução): encerra já.
                Ok(Ctl::Shutdown) | Err(TryRecvError::Disconnected) => {
                    let _ = ch.commands.send(UiCommand::CancelRun);
                    return End::Cancelled;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        while let Ok(ev) = ch.events.try_recv() {
            project(ev, &mut st, &mut out);
        }
        match ch.events_data.recv_timeout(POLL) {
            Ok(ev) => {
                project(ev, &mut st, &mut out);
                while st.end.is_none()
                    && let Ok(ev) = ch.events_data.try_recv()
                {
                    project(ev, &mut st, &mut out);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) if st.end.is_none() => {
                fail(&mut st, &mut out, "O Slim encerrou sem concluir a resposta.".into());
            }
            Err(RecvTimeoutError::Disconnected) => {}
        }
        // Libera quem estava esperando espaço nas filas do Slim.
        ch.lane_space.notify();
        for command in reply.drain(..) {
            let _ = ch.commands.send(command);
        }
        if st.end.is_none() && st.refused.is_some_and(|t| t.elapsed() > REFUSAL_WAIT) {
            fail(&mut st, &mut out, "O Slim não aceitou a mensagem.".into());
        }
        let any = !out.is_empty();
        for ev in out.drain(..) {
            if tx.send(ev).is_err() {
                let _ = ch.commands.send(UiCommand::CancelRun);
                return End::Cancelled;
            }
        }
        if any {
            crate::agent::wake();
        }
        if let Some(end) = st.end {
            return end;
        }
        if let Some(at) = cancel_at {
            // Só há o que cancelar depois que a execução começa.
            if st.running && !cancel_sent {
                cancel_sent = ch.commands.send(UiCommand::CancelRun).is_ok();
            }
            if at.elapsed() > STOP_GRACE {
                return End::Cancelled;
            }
        }
    }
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

    #[test]
    fn args_cover_mode_model_and_resume() {
        assert_eq!(build_args(&req(None, Autonomy::Edit, " ", "oi"), None).unwrap(), ["--prompt", "oi"]);
        assert_eq!(build_args(&req(None, Autonomy::Full, "", "--plan"), None).unwrap(), ["--prompt", "--plan"]);
        assert_eq!(
            build_args(&req(Some("tui-1-2-3"), Autonomy::ReadOnly, "sol", "x"), None).unwrap(),
            ["--prompt", "x", "--read-only", "--model", "sol", "--resume", "/proj/.slim/sessions/tui-1-2-3.jsonl"]
        );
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
        assert_eq!(args, ["--prompt", "You are the coordinator.\n\n---\n\nBoard: #3 calls you.", "--mcp-config", "/tmp/q.toml"]);
        // Na conversa retomada o papel já está lá.
        r.resume = Some("tui-1".into());
        assert_eq!(prompt_text(&r), "Board: #3 calls you.");
        // Só leitura: fica no automático (senão o Slim tira as ferramentas do quadro) e leva a regra
        // em toda mensagem.
        r.autonomy = Autonomy::ReadOnly;
        let args = build_args(&r, Some(Path::new("/tmp/q.toml"))).unwrap();
        assert!(!args.contains(&"--read-only".to_string()), "{args:?}");
        assert_eq!(args[1], format!("{SWARM_READ_ONLY}\n\nBoard: #3 calls you."));
        r.resume = None;
        assert!(prompt_text(&r).starts_with("You are the coordinator.\n\n---\n\nYou are a read-only member"));
        // Fora do swarm nada muda no texto.
        assert_eq!(prompt_text(&req(None, Autonomy::ReadOnly, "", "oi")), "oi");
    }

    #[test]
    fn the_board_config_is_toml_with_every_value_quoted_and_goes_away_after_the_run() {
        let sw = board("/apps/a \"b\"\\c", &["--swarm-mcp", "/d/x y", "back\nend"]);
        assert_eq!(
            mcp_toml(&sw),
            "[mcp.servers.\"slim_swarm\"]\ncommand = \"/apps/a \\\"b\\\"\\\\c\"\nargs = [\"--swarm-mcp\", \"/d/x y\", \"back\\nend\"]\nexposure = \"direct\"\ndescription = \"The shared board of this Slim Desktop swarm\"\n"
        );
        let (a, b) = (McpFile::write(&sw).unwrap(), McpFile::write(&sw).unwrap());
        assert_ne!(a.0, b.0, "cada execução tem o seu arquivo");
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
        assert!(st.outputs.is_empty());
        let out: Vec<AgentEvent> = out.into_iter().filter(|e| *e != AgentEvent::Beat).collect();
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
            list,
            todos(&[]),
        ]);
        assert!(st.todo_calls.is_empty() && st.outputs.is_empty());
        let out: Vec<AgentEvent> = out.into_iter().filter(|e| *e != AgentEvent::Beat).collect();
        let json = r#"{"todos":[{"content":"ler","status":"completed"},{"content":"editar","status":"in_progress"},{"content":"testar","status":"pending"},{"content":"x","status":"cancelled"}]}"#;
        assert_eq!(
            out,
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
        let out: Vec<AgentEvent> = out.into_iter().filter(|e| *e != AgentEvent::Beat).collect();
        assert_eq!(
            out,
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
    }

    #[test]
    fn a_refused_prompt_fails_with_the_reason_that_follows() {
        let (st, out) = feed(vec![
            UiEvent::Notification { message: "aviso comum".into() },
            UiEvent::RestoreDraft { text: "oi".into() },
            UiEvent::Notification { message: "No provider connected. Use /login.".into() },
        ]);
        assert_eq!(st.end, Some(End::Failed));
        assert_eq!(out, [AgentEvent::Raw("aviso comum".into()), AgentEvent::Error("No provider connected. Use /login.".into())]);
        // Com a execução em curso, devolver o rascunho não é recusa.
        let (st, _) = feed(vec![UiEvent::run_started(1), UiEvent::RestoreDraft { text: "x".into() }]);
        assert!(st.refused.is_none() && st.end.is_none());
    }

    #[test]
    fn questions_and_approvals_wait_for_the_person() {
        let id = |s: &str| slim_tui::api::InteractionRequestId(s.into());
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
        assert!(matches!(&q, UiCommand::AnswerQuestion { request_id, answer } if *request_id == id("q1") && answer.answer == "src"));
        assert_eq!(answer(&mut st, "a1", Reply::Approve), Some(UiCommand::Approve { request_id: id("a1") }));
        assert_eq!(answer(&mut st, "a1", Reply::Approve), None, "cada pedido é respondido uma vez");
        assert_eq!(answer(&mut st, "i1", Reply::Text("feat/x".into())), Some(UiCommand::AnswerInput { request_id: id("i1"), answer: "feat/x".into() }));
        // Resposta que não cabe no pedido recusa em vez de deixar o agente esperando.
        let (mut st, _) = feed(vec![UiEvent::ApprovalRequired { request_id: id("a2"), summary: "x".into(), persisted: false }, UiEvent::QuestionRequired { request_id: id("q2"), question: "?".into(), options: vec![], persisted: false }]);
        assert_eq!(answer(&mut st, "a2", Reply::Text("sim".into())), Some(UiCommand::Reject { request_id: id("a2") }));
        assert_eq!(answer(&mut st, "q2", Reply::Choice(3, "x".into())), Some(UiCommand::Reject { request_id: id("q2") }));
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
        let handle = spawn(r);
        let mut events = Vec::new();
        loop {
            let ev = handle.rx.recv_timeout(Duration::from_secs(30)).expect("o Slim respondeu a tempo");
            let last = matches!(ev, AgentEvent::Exited { .. });
            if ev != AgentEvent::Beat {
                events.push(ev);
            }
            if last {
                return events;
            }
        }
    }

    /// Roda em processo próprio, chamado por `native_run_streams_persists_and_resumes`: o Slim lê
    /// provedor, chave e configuração do ambiente, que não pode ser trocado com outros testes rodando.
    #[test]
    #[ignore = "processo filho do teste native_run_streams_persists_and_resumes"]
    fn e2e_child() {
        let dir = PathBuf::from(std::env::var_os("SLIM_DESKTOP_SLIM_E2E_DIR").expect("chamado pelo teste pai"));
        let first = turn(&dir, None, "primeira pergunta");
        let id = first.iter().find_map(|e| if let AgentEvent::SessionId(id) = e { Some(id.clone()) } else { None }).expect("sessão criada");
        let text: String = first.iter().filter_map(|e| if let AgentEvent::TextDelta(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Olá do Slim", "{first:?}");
        assert!(first.contains(&AgentEvent::Done { summary: "10 tokens de entrada, 2 de saída".into(), is_error: false }), "{first:?}");
        assert_eq!(first.last(), Some(&AgentEvent::Exited { code: Some(0), stderr_tail: String::new() }));
        assert!(session_path(&dir, &id).unwrap().is_file());

        let second = turn(&dir, Some(&id), "segunda pergunta");
        assert!(second.contains(&AgentEvent::SessionId(id)), "{second:?}");
        assert!(second.iter().any(|e| matches!(e, AgentEvent::Done { is_error: false, .. })), "{second:?}");

        // Agente de swarm (só leitura, como um verificador): o Slim recebe o servidor do quadro
        // de verdade só nesta execução, roda no automático e a ferramenta chega ao quadro.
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
        let leftover = std::fs::read_dir(std::env::temp_dir()).unwrap().filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().starts_with(&format!("slim-desktop-swarm-{}-", std::process::id())));
        assert!(!leftover, "o arquivo do --mcp-config some depois da execução");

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
        assert!(resumed.contains("primeira pergunta") && resumed.contains("Olá do Slim"), "a retomada levou o histórico: {resumed}");
    }
}
