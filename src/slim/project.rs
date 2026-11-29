use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Completed,
    Failed,
    Cancelled,
}

/// Pedido do agente esperando a pessoa (ou já respondido, para reabrir se o Slim recusar).
#[derive(Clone)]
pub(super) struct Asked {
    pub(super) request_id: InteractionRequestId,
    pub(super) kind: AskKind,
    pub(super) text: String,
    pub(super) options: Vec<String>,
}

/// Saída completa de uma ferramenta chegando em páginas: guarda o começo e o fim (o erro costuma
/// estar no fim) e conta o que ficou de fora do meio.
#[derive(Default)]
pub(super) struct Page {
    pub(super) call: String,
    pub(super) head: String,
    pub(super) tail: String,
    pub(super) total: usize,
    pub(super) max: usize,
    pub(super) head_tail_direct: Option<String>,
}

impl Page {
    pub(super) fn limit(&self) -> usize {
        if self.max == 0 {
            MAX_TOOL_OUTPUT
        } else {
            self.max
        }
    }

    pub(super) fn push(&mut self, text: &str) {
        let half = self.limit() / 2;
        self.total = self.total.saturating_add(text.len());
        let cut = if self.tail.is_empty() {
            crate::text_util::floor_char_boundary(text, half.saturating_sub(self.head.len()))
        } else {
            0
        };
        self.head.push_str(&text[..cut]);
        self.tail.push_str(&text[cut..]);
        // Corta de vez em quando (não a cada página): o fim nunca passa de duas metades.
        if self.tail.len() > 2 * half {
            let from = crate::text_util::ceil_char_boundary(&self.tail, self.tail.len() - half);
            self.tail.drain(..from);
        }
    }

    pub(super) fn text(mut self) -> String {
        if let Some(direct) = self.head_tail_direct.take() {
            return direct;
        }
        let max = self.limit();
        let half = max / 2;
        let kept = self.head.len() + self.tail.len();
        if kept == self.total && kept <= max {
            return self.head + &self.tail;
        }
        if self.tail.len() > half {
            let from = crate::text_util::ceil_char_boundary(&self.tail, self.tail.len() - half);
            self.tail.drain(..from);
        }
        let omitted = self.total.saturating_sub(self.head.len() + self.tail.len());
        format!(
            "{}\n… ({omitted} caracteres omitidos) …\n{}",
            self.head, self.tail
        )
    }
}

/// Corta um texto longo guardando o começo e o fim.
pub(crate) fn clip_ends(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut p = Page {
        max,
        ..Page::default()
    };
    p.push(s);
    p.text()
}

#[derive(Default)]
pub(super) struct ToolsState {
    /// Saída de cada ferramenta (a prévia, depois a completa), guardada até o fim dela.
    pub(super) outputs: HashMap<String, String>,
    /// Chamadas da ferramenta `todo` do Slim em curso (id → argumentos): só aparecem se falharem,
    /// porque a lista em si chega por `TodoChanged`.
    pub(super) todo_calls: HashMap<String, String>,
    /// Última lista de tarefas mostrada (JSON), para não repetir o mesmo passo.
    pub(super) last_todos: Option<String>,
    /// Quantas listas já viraram passo; dá um id próprio a cada versão.
    pub(super) todo_steps: u64,
    /// Páginas pedidas ao Slim (id do pedido → saída sendo juntada).
    pub(super) pages: HashMap<u64, Page>,
    pub(super) next_page: u64,
    /// Fins de ferramenta esperando a saída completa: id da chamada → (nome, deu certo).
    pub(super) held: HashMap<String, (String, bool)>,
    /// Fim da execução esperando as páginas que faltam, e desde quando.
    pub(super) deferred: Option<(UiEvent, Instant)>,
    /// Linhas acrescentadas e tiradas de cada edição, do resumo do Slim.
    pub(super) edit_stats: HashMap<String, (usize, usize)>,
    /// Chamadas que começaram e ainda não deram saída: o progresso delas vira atividade.
    pub(super) live_tools: HashSet<String>,
}

#[derive(Default)]
pub(super) struct ShellState {
    /// Comando "!" da pessoa em curso (número do pedido), se ele chegou a rodar e o aviso que o
    /// Slim deu antes (a recusa, se ele não rodou).
    pub(super) pending: Option<u64>,
    pub(super) ran: bool,
    pub(super) note: Option<String>,
    /// A saída de um `!` passou a esperar a próxima mensagem dentro do motor (`true`), ou uma
    /// mensagem a levou (`false`); o motor guarda.
    pub(super) notes: Option<bool>,
}

#[derive(Default)]
pub(super) struct UsageState {
    /// Tokens desta mensagem (entrada, saída), somados dos pedidos ao provedor.
    pub(super) tokens: (u64, u64),
    /// Contexto usado e janela do modelo, como o Slim estima.
    pub(super) context: (u64, u64),
    /// Tokens lidos e escritos em prompt cache nesta execução.
    pub(super) cache_read: u64,
    pub(super) cache_write: u64,
    /// Última compactação aplicada nesta execução: `(tokens_before, tokens_after, duration_ms)`.
    pub(super) last_compaction: Option<(u64, u64, u64)>,
    pub(super) context_updates: Vec<ContextUpdate>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) running: bool,
    pub(super) tools: ToolsState,
    pub(super) shell: ShellState,
    pub(super) usage: UsageState,
    /// O Slim devolveu a mensagem sem iniciar; o motivo chega no aviso seguinte.
    pub(super) refused: Option<Instant>,
    /// Pedidos esperando a pessoa, pelo id mostrado.
    pub(super) asks: HashMap<String, Asked>,
    /// Pedidos já respondidos, até o Slim confirmar.
    pub(super) answered: HashMap<String, Asked>,
    pub(super) end: Option<End>,
    /// Identificação da execução que encerrou (para descartar `RunStarted` atrasado na fila de dados).
    pub(super) ended_run_id: Option<u64>,
    pub(super) ended_admission: Option<PromptAdmission>,
    /// Comandos para o Slim pedidos ao traduzir (páginas, mensagens em trânsito).
    pub(super) cmds: Vec<UiCommand>,
    /// O Slim ainda vai repetir o texto da mensagem que começou esta execução.
    pub(super) echo: bool,
    /// Mensagens em trânsito mandadas e ainda sem confirmação, na ordem.
    pub(super) steers: VecDeque<String>,
    /// Mensagens em trânsito escritas antes de a execução começar.
    pub(super) steer_backlog: Vec<String>,
    /// Mensagens em trânsito que o Slim confirmou (já estão na conversa).
    pub(super) shown: Vec<String>,
    pub(super) paused: bool,
    pub(super) activity: Option<String>,
    /// Execução de um `/compact`.
    pub(super) compact: bool,
    /// Sessão que o Slim acabou de informar (o motor se registra com ela).
    pub(super) session: Option<String>,
    /// Jobs informados durante a execução.
    pub(super) jobs: Option<Vec<ShellJobInfo>>,
    /// Erro fatal: o motor fecha depois desta execução.
    pub(super) dead: bool,
    /// A mensagem mandada ao Slim (cada uma tem o seu número) e se a execução dela começou.
    pub(super) admission: Option<PromptAdmission>,
    pub(super) ours: bool,
    /// A mensagem esperando o Slim confirmar o modo e as imagens.
    pub(super) gate: Option<Gate>,
    /// O Slim recusou a mensagem porque estava numa execução que começou sozinho.
    pub(super) busy: bool,
    /// Modo e imagens anexadas que o Slim informou (o motor guarda).
    pub(super) mode: Option<OperatingMode>,
    pub(super) attached: Option<Vec<String>>,
    /// Para fora da conversa: a saída de um job, o login de um servidor MCP, a lista do `/mcp`.
    pub(super) notices: Vec<Notice>,
    pub(super) mcp: Option<String>,
    pub(super) mcp_views: Option<Vec<McpServerView>>,
    pub(super) subagents: Option<Vec<SubagentInfo>>,
    /// O turno do agente acabou (`AssistantEnded`): o próximo texto é outra mensagem dele.
    pub(super) text_ended: bool,
    /// O raciocínio do ciclo acabou (`ThinkingEnded`): o próximo é outro bloco.
    pub(super) thinking_ended: bool,
    /// A mensagem falhou porque o Slim abriu sem login do provedor (o motor guarda).
    pub(super) no_provider: bool,
}

/// A mensagem só vai ao Slim depois que ele confirma o modo pedido (`ModeChanged`) e responde a
/// cada imagem (`AttachmentsChanged` ou o aviso do erro): uma troca recusada não deixa a
/// mensagem rodar no modo errado, e uma imagem que não entrou falha a mensagem.
pub(super) struct Gate {
    pub(super) mode: Option<OperatingMode>,
    pub(super) images: usize,
    /// O Slim estava ocupado: as respostas que faltam são contadas, mas a mensagem não vai.
    pub(super) refused: bool,
    pub(super) prompt: Option<UiCommand>,
    pub(super) since: Instant,
}

/// Respondeu tudo o que a mensagem esperava: ela vai (a menos que o Slim tenha recusado).
pub(super) fn open_gate(st: &mut State) {
    if st
        .gate
        .as_ref()
        .is_some_and(|g| g.mode.is_none() && g.images == 0)
        && let Some(g) = st.gate.take()
        && !g.refused
        && let Some(prompt) = g.prompt
    {
        st.cmds.push(prompt);
    }
}

/// Avisos do Slim quando não anexa uma imagem (`AttachImage`).
pub(super) fn image_refused(message: &str) -> bool {
    message.starts_with("image: ")
        || message.starts_with("Image limit reached")
        || message.ends_with("does not accept images")
}

/// Fim da linha "Concluído": os tokens da mensagem, no formato que `session_tokens` lê.
pub(super) fn done_summary(st: &State) -> String {
    match st.usage.tokens {
        (0, 0) => String::new(),
        (i, o) => {
            let mut base = format!("{} tokens de entrada, {} de saída", int_br(i), int_br(o));
            if st.usage.cache_read > 0 && i > 0 {
                let pct = ((u128::from(st.usage.cache_read) * 100) / u128::from(i)).min(100);
                base.push_str(&format!(" · {pct}% cache"));
            }
            base
        }
    }
}

pub(super) fn fail(st: &mut State, out: &mut Vec<AgentEvent>, message: String) {
    out.push(AgentEvent::Error(message));
    st.end = Some(End::Failed);
}

/// Fins que esperam a saída completa das ferramentas (o cancelamento não espera).
pub(super) fn waits_for_pages(ev: &UiEvent) -> bool {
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
pub(super) fn paused_reason(label: &str) -> Option<String> {
    let rest = label.strip_prefix("Conexão pausada")?;
    let reason = match rest.split_once("Esc para cancelar · ") {
        Some((_, r)) => r,
        None => rest.rsplit(" · ").next().unwrap_or(""),
    };
    Some(reason.trim().to_string())
}

/// A execução voltou a andar depois de uma pausa da conexão.
pub(super) fn resumes(ev: &UiEvent) -> bool {
    match ev {
        UiEvent::ProviderPhaseChanged { label, .. } => paused_reason(label).is_none(),
        UiEvent::AssistantDelta { .. }
        | UiEvent::ThinkingDelta { .. }
        | UiEvent::ToolStarted { .. }
        | UiEvent::RetryScheduled { .. } => true,
        other => {
            other.is_run_terminal()
                || matches!(
                    other,
                    UiEvent::PromptRunCompleted { .. }
                        | UiEvent::PromptRunStopped { .. }
                        | UiEvent::PromptRunCancelled { .. }
                        | UiEvent::PromptRunFailed { .. }
                )
        }
    }
}

pub(super) fn is_job_completed_toast(message: &str) -> bool {
    let trimmed = message.trim();
    trimmed.starts_with("shell-") && trimmed.contains(" · concluído")
}

/// Fase do pedido ao provedor em português (o terminal mostra em inglês).
pub(super) fn phase_label(phase: slim_core::ProviderPhase, label: &str) -> String {
    use slim_core::ProviderPhase as P;
    match phase {
        P::Compacting if label == "Compacting context" => "Resumindo o contexto".into(),
        P::Connecting if label == "Connecting to provider" => "Conectando ao provedor".into(),
        P::HeadersReceived => "Esperando o primeiro byte do provedor".into(),
        P::FirstByte => "Conexão aberta, esperando o conteúdo".into(),
        P::FirstSemantic => "O provedor está respondendo".into(),
        P::PreparingTool => match label.strip_prefix("Preparing tool") {
            // O programa do modo Code, como o terminal diz ("Preparando programa · 1,2 KB").
            Some(rest) if rest.starts_with(" · codemode") => {
                format!("Preparando programa{}", &rest[" · codemode".len()..])
            }
            Some(rest) if rest.starts_with(" · batch_code") => {
                format!("Preparando programa{}", &rest[" · batch_code".len()..])
            }
            Some(rest) => format!("Preparando ferramenta{rest}"),
            None => label.into(),
        },
        _ => label.into(),
    }
}

pub(super) fn activity(st: &mut State, out: &mut Vec<AgentEvent>, label: String) {
    if !label.trim().is_empty() && st.activity.as_deref() != Some(label.as_str()) {
        st.activity = Some(label.clone());
        out.push(AgentEvent::Activity(label));
    }
}

/// O resumo de entrada que o Slim manda ("path=src/a.rs · +3 -1", "command=ls · limit 600s")
/// no formato que a conversa lê (`{"path":…,"added":3,"removed":1}`); o que não se reconhece fica
/// como texto. Devolve também as linhas da edição, quando vêm.
pub(super) fn tool_input(name: &str, summary: &str) -> (String, Option<(usize, usize)>) {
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
    let Some((key, value)) = body.split_once('=') else {
        return (summary.to_string(), stats);
    };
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
pub(super) fn diff_input(diff: &slim_core::ToolEditDiff, stats: Option<(usize, usize)>) -> String {
    let mut patch = String::new();
    for h in &diff.hunks {
        patch.push_str(&format!(
            "@@ -{0},{1} +{0},{2} @@\n",
            h.start_line,
            h.removed.len(),
            h.added.len()
        ));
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
    let (added, removed) = stats.unwrap_or_else(|| {
        diff.hunks
            .iter()
            .fold((0, 0), |(a, r), h| (a + h.added.len(), r + h.removed.len()))
    });
    serde_json::json!({ "path": diff.path, "added": added, "removed": removed, "patch": patch })
        .to_string()
}

pub(super) fn request_page(
    st: &mut State,
    page: Page,
    handle: ContentHandle,
    cursor: Option<PageCursor>,
) {
    st.tools.next_page += 1;
    let n = st.tools.next_page;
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
    st.tools.pages.insert(n, page);
}

/// A saída completa chegou (ou não vai chegar): o fim da ferramenta, se esperava, sai agora.
pub(super) fn page_done(st: &mut State, out: &mut Vec<AgentEvent>, page: Page, complete: bool) {
    let call = page.call.clone();
    if complete && (page.total > 0 || page.head_tail_direct.is_some()) {
        st.tools.outputs.insert(call.clone(), page.text());
    }
    if !st.tools.pages.values().any(|p| p.call == call)
        && let Some((name, success)) = st.tools.held.remove(&call)
    {
        end_tool(st, out, call, name, success);
    }
    if st.tools.pages.is_empty()
        && let Some((ev, _)) = st.tools.deferred.take()
    {
        project(ev, st, out);
    }
}

/// Sem esperar mais pelas páginas: os fins de ferramenta saem com a prévia.
pub(super) fn flush_held_tools(st: &mut State, out: &mut Vec<AgentEvent>) {
    st.tools.pages.clear();
    let mut held: Vec<(String, (String, bool))> = st.tools.held.drain().collect();
    held.sort();
    for (call, (name, success)) in held {
        end_tool(st, out, call, name, success);
    }
}

/// Sem esperar mais: os fins de ferramenta saem com a prévia e o fim da execução segue.
pub(super) fn flush_pages(st: &mut State, out: &mut Vec<AgentEvent>) {
    flush_held_tools(st, out);
    if let Some((ev, _)) = st.tools.deferred.take() {
        project(ev, st, out);
    }
}

pub(super) fn end_tool(
    st: &mut State,
    out: &mut Vec<AgentEvent>,
    id: String,
    name: String,
    success: bool,
) {
    let output = st.tools.outputs.remove(&id).unwrap_or_default();
    match st.tools.todo_calls.remove(&id) {
        // A lista já virou passo pelo `TodoChanged`.
        Some(_) if success => {}
        // Falhou: o passo aparece como qualquer ferramenta, para o erro ficar visível.
        Some(input) => {
            out.push(AgentEvent::ToolStart {
                id: id.clone(),
                name,
                input,
            });
            out.push(AgentEvent::ToolEnd {
                id,
                output,
                is_error: true,
            });
        }
        None => out.push(AgentEvent::ToolEnd {
            id,
            output,
            is_error: !success,
        }),
    }
}

/// Mensagem em trânsito: vai para o Slim se a execução já começou; senão, quando começar.
pub(super) fn steer(st: &mut State, text: String) {
    if st.running && st.end.is_none() {
        st.cmds.push(UiCommand::Steer(text.clone()));
        st.steers.push_back(text);
    } else {
        st.steer_backlog.push(text);
    }
}

/// A execução começou: as mensagens em trânsito escritas antes vão agora.
pub(super) fn started(st: &mut State, out: &mut Vec<AgentEvent>) {
    st.running = true;
    st.refused = None;
    for text in std::mem::take(&mut st.steer_backlog) {
        steer(st, text);
    }
    out.push(AgentEvent::Beat);
}

pub(super) fn take_item(list: &mut Vec<String>, text: &str) -> bool {
    match list.iter().position(|t| t == text) {
        Some(i) => {
            list.remove(i);
            true
        }
        None => false,
    }
}

/// Traduz um evento do Slim em eventos da conversa.
pub(super) fn complete(st: &mut State, out: &mut Vec<AgentEvent>, summary: String) {
    out.push(AgentEvent::Done {
        summary,
        is_error: false,
    });
    st.end = Some(End::Completed);
}

pub(super) fn cancelled(st: &mut State, out: &mut Vec<AgentEvent>) {
    flush_held_tools(st, out);
    st.tools.deferred = None;
    st.end = Some(End::Cancelled);
}

pub(super) fn fail_no_provider(st: &mut State, out: &mut Vec<AgentEvent>) {
    st.no_provider = true;
    fail(st, out, NO_PROVIDER_PT.into());
}

pub(super) fn activity_or_beat(st: &mut State, out: &mut Vec<AgentEvent>, label: String) -> bool {
    let before = out.len();
    activity(st, out, label);
    out.len() == before
}

pub(super) fn project(ev: UiEvent, st: &mut State, out: &mut Vec<AgentEvent>) {
    // Fim com saídas completas de ferramenta ainda chegando: espera por elas (até `PAGE_WAIT`).
    if waits_for_pages(&ev) && !st.tools.pages.is_empty() {
        if st.tools.deferred.is_none() {
            st.tools.deferred = Some((ev, Instant::now()));
        }
        return;
    }
    if st.paused && resumes(&ev) {
        st.paused = false;
        out.push(AgentEvent::Paused(None));
    }
    match ev {
        UiEvent::SessionSnapshot { session_id, .. }
        | UiEvent::SessionRestored { session_id, .. } => {
            let id = session_id.0.to_string();
            st.session = Some(id.clone());
            out.push(AgentEvent::SessionId(id));
        }
        UiEvent::PromptRunStarted { admission, .. } => {
            if st.admission == Some(admission) {
                st.ours = true;
            }
            // A mensagem leva a saída dos "!" que esperava (o despertar de um job não leva).
            st.shell.notes = Some(false);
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
        UiEvent::ToolStarted {
            call_id,
            name,
            arguments_summary,
            ..
        } if name == "todo" => {
            st.tools
                .todo_calls
                .insert(call_id.0.to_string(), arguments_summary);
        }
        UiEvent::ToolStarted {
            call_id,
            name,
            arguments_summary,
            ..
        } => {
            let id = call_id.0.to_string();
            st.tools.live_tools.insert(id.clone());
            if st.shell.pending.is_some() {
                st.shell.ran = true;
            }
            let (input, stats) = tool_input(&name, &arguments_summary);
            if let Some(stats) = stats {
                st.tools.edit_stats.insert(id.clone(), stats);
            }
            out.push(AgentEvent::ToolStart { id, name, input });
        }
        UiEvent::ToolOutput {
            call_id,
            output,
            content_handle,
            ..
        } => {
            let id = call_id.0.to_string();
            st.tools.live_tools.remove(&id);
            st.tools
                .outputs
                .insert(id.clone(), clip_ends(&output, MAX_TOOL_OUTPUT));
            // O evento traz só a primeira linha: a saída inteira vem do Slim em páginas.
            if let Some(handle) = content_handle {
                request_page(
                    st,
                    Page {
                        call: id,
                        ..Page::default()
                    },
                    handle,
                    None,
                );
            }
            out.push(AgentEvent::Beat);
        }
        UiEvent::ToolDiff { call_id, diff, .. } => {
            let id = call_id.0.to_string();
            let input = diff_input(&diff, st.tools.edit_stats.get(&id).copied());
            out.push(AgentEvent::ToolInput { id, input });
        }
        // Uma chamada que o programa do modo Code fez (`slim.read`, `mcp.servidor.tool`): a linha
        // dela abriu com `ToolStarted`; o fim traz a saída, o diff de uma edição e o resultado,
        // como o terminal aplica (saída, diff, fim).
        UiEvent::ToolStepEnded {
            batch_id,
            call_id,
            name,
            success,
            duration_ms,
            output,
            diff,
        } => {
            project(
                UiEvent::ToolOutput {
                    batch_id: batch_id.clone(),
                    call_id: call_id.clone(),
                    name: name.clone(),
                    output,
                    content_handle: None,
                },
                st,
                out,
            );
            if let Some(diff) = diff {
                project(
                    UiEvent::ToolDiff {
                        batch_id: batch_id.clone(),
                        call_id: call_id.clone(),
                        diff,
                    },
                    st,
                    out,
                );
            }
            project(
                UiEvent::ToolEnded {
                    batch_id,
                    call_id,
                    name,
                    success,
                    duration_ms,
                },
                st,
                out,
            );
        }
        UiEvent::ToolEnded {
            call_id,
            name,
            success,
            ..
        } => {
            let id = call_id.0.to_string();
            st.tools.live_tools.remove(&id);
            if st.tools.pages.values().any(|p| p.call == id) {
                st.tools.held.insert(id, (name, success));
            } else {
                end_tool(st, out, id, name, success);
            }
        }
        UiEvent::ContentPageLoaded {
            handle,
            request_id,
            cursor,
            text,
            next_cursor,
        } => {
            if let Some(mut page) = st.tools.pages.remove(&request_id.0) {
                if page.total == 0 && cursor.is_none() && next_cursor.is_none() {
                    page.head_tail_direct = Some(text);
                    page_done(st, out, page, true);
                } else {
                    page.push(&text);
                    match next_cursor {
                        Some(cursor) if page.total < PAGE_CAP => {
                            request_page(st, page, handle, Some(cursor))
                        }
                        _ => page_done(st, out, page, true),
                    }
                }
            }
        }
        UiEvent::ContentPageFailed { request_id, .. } => {
            if let Some(page) = st.tools.pages.remove(&request_id.0) {
                page_done(st, out, page, false);
            }
        }
        UiEvent::TodoChanged { items } => todo_step(st, out, &items),
        UiEvent::RunCompleted { run_id } => {
            st.ended_run_id = Some(run_id);
            // Como o terminal: o fim com tarefas da lista ainda abertas não passa calado.
            let open = if st.compact { 0 } else { open_todos(st) };
            if open > 0 {
                out.push(AgentEvent::Raw(format!(
                    "Execução encerrada; {open} tarefa(s) registrada(s) continuam pendentes."
                )));
            }
            complete(st, out, done_summary(st));
        }
        UiEvent::PromptRunCompleted { admission, run_id } => {
            st.ended_run_id = Some(run_id);
            st.ended_admission = Some(admission);
            // Como o terminal: o fim com tarefas da lista ainda abertas não passa calado.
            let open = if st.compact { 0 } else { open_todos(st) };
            if open > 0 {
                out.push(AgentEvent::Raw(format!(
                    "Execução encerrada; {open} tarefa(s) registrada(s) continuam pendentes."
                )));
            }
            complete(st, out, done_summary(st));
        }
        UiEvent::RunStopped { run_id, message } => {
            st.ended_run_id = Some(run_id);
            if message.contains("Provider safety filter refused")
                || message.contains("Provider response was filtered")
            {
                fail(
                    st,
                    out,
                    "O filtro de segurança deste modelo bloqueou a resposta com base no contexto da conversa. Troque para outro modelo ou compacte/inicie uma nova sessão — tentar de novo no mesmo modelo costuma bater no mesmo filtro e reescrever o cache à toa.".into(),
                );
            } else {
                fail(
                    st,
                    out,
                    format!("O Slim parou antes de concluir: {message}"),
                );
            }
        }
        UiEvent::PromptRunStopped {
            admission,
            run_id,
            message,
        } => {
            st.ended_run_id = Some(run_id);
            st.ended_admission = Some(admission);
            if message.contains("Provider safety filter refused")
                || message.contains("Provider response was filtered")
            {
                fail(
                    st,
                    out,
                    "O filtro de segurança deste modelo bloqueou a resposta com base no contexto da conversa. Troque para outro modelo ou compacte/inicie uma nova sessão — tentar de novo no mesmo modelo costuma bater no mesmo filtro e reescrever o cache à toa.".into(),
                );
            } else {
                fail(
                    st,
                    out,
                    format!("O Slim parou antes de concluir: {message}"),
                );
            }
        }
        UiEvent::RunCancelled { run_id } => {
            st.ended_run_id = Some(run_id);
            cancelled(st, out);
        }
        UiEvent::PromptRunCancelled { admission, run_id } => {
            st.ended_run_id = Some(run_id);
            st.ended_admission = Some(admission);
            cancelled(st, out);
        }
        UiEvent::FatalError { message, .. } => {
            st.dead = true;
            fail(st, out, message);
        }
        UiEvent::RunFailed { run_id, message } => {
            st.ended_run_id = run_id;
            fail(st, out, message);
        }
        UiEvent::PromptRunFailed {
            admission,
            run_id,
            message,
        } => {
            st.ended_run_id = run_id;
            st.ended_admission = Some(admission);
            fail(st, out, message);
        }
        // A mensagem não chegou a rodar: o motivo é o erro dela. Ocupado com uma execução que
        // começou sozinho, o Slim recusa e a mensagem vai quando essa acabar.
        UiEvent::PromptPreparationFailed { admission, message }
            if st.admission == Some(admission) =>
        {
            if message == BUSY_PROMPT && !st.ours {
                st.busy = true;
            } else if message == NO_PROVIDER {
                fail_no_provider(st, out);
            } else {
                fail(st, out, message);
            }
        }
        // Skill sem tarefa ("/revisar"): o motivo vem no aviso seguinte, como numa recusa.
        UiEvent::PromptPreparationHandled { admission, .. } if st.admission == Some(admission) => {
            st.refused = Some(Instant::now())
        }
        UiEvent::PromptPreparationCancelled { admission } if st.admission == Some(admission) => {
            cancelled(st, out)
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
        UiEvent::Notification { message }
            if st.gate.as_ref().is_some_and(|g| g.images > 0 && !g.refused)
                && image_refused(&message) =>
        {
            st.gate = None;
            fail(
                st,
                out,
                format!("O Slim não anexou a imagem da mensagem: {message}"),
            );
        }
        UiEvent::Notification { message }
            if st.gate.is_some() && (message == BUSY_MODE || message == BUSY) =>
        {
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
        UiEvent::UserShellFinished { request_id } if st.shell.pending == Some(request_id) => {
            st.shell.pending = None;
            let note = st.shell.note.take();
            if st.shell.ran {
                st.shell.notes = Some(true);
                out.extend(note.map(AgentEvent::Raw));
                complete(st, out, String::new());
            } else {
                fail(
                    st,
                    out,
                    note.unwrap_or_else(|| "O Slim não rodou o comando.".into()),
                );
            }
        }
        UiEvent::JobOutput { id, output, .. } => st.notices.push(Notice::JobOutput {
            id,
            command: String::new(),
            text: output.text,
        }),
        UiEvent::McpServersChanged { servers } => {
            st.mcp = Some(mcp_lines(&servers));
            st.mcp_views = Some(servers);
        }
        UiEvent::SubagentsChanged { subagents } => {
            st.subagents = Some(subagents);
        }
        UiEvent::McpAuthorization {
            name,
            url,
            browser_opened,
        } => st.notices.push(Notice::McpLogin {
            name,
            url: url.expose().to_string(),
            opened: browser_opened,
        }),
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
        UiEvent::Notification { message }
            if message == NO_PROVIDER && !st.running && (st.refused.is_some() || st.compact) =>
        {
            fail_no_provider(st, out)
        }
        UiEvent::Notification { message } if st.refused.is_some() => fail(st, out, message),
        // `/compact` que não chegou a rodar ("Already compacted", "Nothing to compact"). O aviso
        // do MCP que chega sozinho depois de abrir não é a resposta dele.
        UiEvent::Notification { message }
            if st.compact && !st.running && !opening_notice(&message) =>
        {
            out.push(AgentEvent::Raw(message));
            complete(st, out, String::new());
        }
        UiEvent::Notification { message }
            if st.shell.pending.is_some() && !st.shell.ran && !opening_notice(&message) =>
        {
            st.shell.note = Some(message)
        }
        // Respostas a um pedido de parada que chegou antes ou depois da preparação: nada a dizer.
        UiEvent::Notification { message }
            if message == "No prompt preparation is active"
                || message == "No matching prompt preparation is active" => {}
        // O app já diz isso ao mostrar a execução que o job acordou, e os concluídos já aparecem na barra de jobs.
        UiEvent::Notification { message }
            if message.starts_with(JOB_WAKE)
                || is_job_completed_toast(&message)
                || message.starts_with(MODEL_APPLIED_PREFIX) => {}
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
        UiEvent::InteractionAcknowledged {
            request_id,
            accepted,
            message,
        } => {
            let id = request_id.0.to_string();
            let asked = st.answered.remove(&id);
            if !accepted {
                out.push(AgentEvent::Raw(format!(
                    "O Slim não aceitou a resposta: {message}"
                )));
                // Uma pergunta volta a esperar a pessoa (o agente continua esperando por ela).
                if let Some(a) = asked.filter(|a| a.kind == AskKind::Question) {
                    out.push(AgentEvent::Ask {
                        id: id.clone(),
                        kind: a.kind,
                        text: a.text.clone(),
                        options: a.options.clone(),
                    });
                    st.asks.insert(id, a);
                }
            }
        }
        UiEvent::RetryScheduled {
            attempt,
            limit,
            wait_ms,
            reason,
        } => {
            let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
            out.push(AgentEvent::Raw(format!(
                "O provedor falhou{why}; tentativa {attempt} de {limit} em {} s.",
                wait_ms.div_ceil(1000)
            )));
        }
        UiEvent::CompactionState {
            tokens_before,
            tokens_after,
            duration_ms,
            ..
        } => {
            st.usage.last_compaction = Some((tokens_before, tokens_after, duration_ms));
            st.usage.context_updates.push(ContextUpdate::Compacted(
                tokens_before,
                tokens_after,
                duration_ms,
            ));
        }
        UiEvent::CompactionCompleted => {
            let notice = match st.usage.last_compaction.take() {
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
        UiEvent::QuestionRequired {
            request_id,
            question,
            options,
            ..
        } => {
            let options: Vec<String> = options
                .into_iter()
                .map(|o| {
                    if o.description.is_empty() {
                        o.label
                    } else {
                        format!("{}\n{}", o.label, o.description)
                    }
                })
                .collect();
            ask(st, out, request_id, AskKind::Question, question, options);
        }
        UiEvent::InputRequired {
            request_id,
            prompt,
            options,
            ..
        } => ask(st, out, request_id, AskKind::Input, prompt, options),
        UiEvent::ApprovalRequired {
            request_id,
            summary,
            ..
        } => ask(st, out, request_id, AskKind::Approval, summary, Vec::new()),
        // Cada pedido ao provedor informa o que gastou (em partes e no fim): tudo soma.
        UiEvent::UsagePartial {
            input_tokens,
            output_tokens,
        }
        | UiEvent::Usage {
            input_tokens,
            output_tokens,
        } => {
            st.usage.tokens = (
                st.usage.tokens.0.saturating_add(input_tokens),
                st.usage.tokens.1.saturating_add(output_tokens),
            );
            out.push(AgentEvent::Beat);
        }
        UiEvent::UsageBreakdown {
            uncached_input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            output_tokens,
            ..
        } => {
            st.usage.cache_read = st.usage.cache_read.saturating_add(cache_read_tokens);
            st.usage.cache_write = st.usage.cache_write.saturating_add(cache_write_tokens);
            st.usage.context_updates.push(ContextUpdate::Usage {
                uncached_input_tokens,
                cache_read_tokens,
                cache_write_tokens,
                output_tokens,
            });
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
            st.usage.context_updates.push(ContextUpdate::Snapshot {
                provider,
                model,
                sizes: ContextSizes {
                    system_bytes,
                    tool_schema_bytes,
                    history_bytes,
                    tool_result_bytes,
                    estimated_tokens,
                    context_window_tokens,
                },
            });
        }
        UiEvent::CacheDriftDetected {
            hit_ratio_pct,
            input_tokens,
            cache_read_tokens,
            cause,
            ..
        } => {
            st.usage
                .context_updates
                .push(ContextUpdate::Drift(CacheDriftInfo {
                    hit_ratio_pct,
                    input_tokens,
                    cache_read_tokens,
                    cause,
                }));
        }
        UiEvent::UsageEstimate {
            context_tokens,
            context_window_tokens,
            ..
        }
        | UiEvent::UsageEstimateForRun {
            context_tokens,
            context_window_tokens,
            ..
        } => {
            let now = (context_tokens, context_window_tokens);
            if context_window_tokens > 0 && now != st.usage.context {
                st.usage.context = now;
                out.push(AgentEvent::Context {
                    used: context_tokens,
                    window: context_window_tokens,
                });
            }
        }
        UiEvent::ProviderPhaseChanged {
            phase,
            label,
            elapsed_ms,
        } => match paused_reason(&label) {
            Some(reason) if !st.paused => {
                st.paused = true;
                out.push(AgentEvent::Paused(Some(reason)));
            }
            Some(_) => {}
            None => {
                if activity_or_beat(st, out, phase_label(phase, &label))
                    && elapsed_ms > 0
                    && phase == slim_core::ProviderPhase::PreparingTool
                {
                    out.push(AgentEvent::Beat);
                }
            }
        },
        UiEvent::ActivityChanged { label } => {
            let label = if label == "Checking authentication" {
                "Conferindo o login".to_string()
            } else {
                label
            };
            if activity_or_beat(st, out, label) {
                out.push(AgentEvent::Beat);
            }
        }
        UiEvent::JobsChanged { jobs } => st.jobs = Some(jobs),
        // A última linha do comando que roda (o shell, o MCP) aparece como o que o agente faz agora.
        // O progresso que chega depois da saída (os fatos do processo) não reabre a atividade.
        UiEvent::ToolProgress {
            call_id,
            name,
            preview,
            ..
        } => {
            out.push(AgentEvent::Beat);
            let line = preview.trim();
            if st.tools.live_tools.contains(call_id.0.as_ref()) && !line.is_empty() {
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
pub(super) fn echo_attachments(echo: &str) -> Option<String> {
    let lines: Vec<&str> = echo
        .lines()
        .rev()
        .take_while(|l| {
            l.ends_with(']') && (l.starts_with("[arquivo · ") || l.starts_with("[shell · "))
        })
        .collect();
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
            (false, true) => out.push_str(&format!(
                " ({size}: cortado, o modelo recebeu só o começo do arquivo)"
            )),
            (false, false) => out.push_str(&format!(" ({size})")),
            (true, true) => out.push_str(" (cortado: o modelo recebeu só o começo do arquivo)"),
            (true, false) => {}
        }
    }
    Some(out)
}

/// Tarefas da última lista que não foram concluídas nem canceladas.
pub(super) fn open_todos(st: &State) -> usize {
    let Some(list) = st
        .tools
        .last_todos
        .as_deref()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
    else {
        return 0;
    };
    list["todos"].as_array().map_or(0, |items| {
        items
            .iter()
            .filter(|i| matches!(i["status"].as_str(), Some("pending" | "in_progress")))
            .count()
    })
}

/// A lista de tarefas do Slim vira um passo `todo_write` no formato que a conversa já lê
/// (`{"todos":[{"content","status"}]}`). Lista vazia ou igual à anterior não gera passo.
pub(super) fn todo_step(
    st: &mut State,
    out: &mut Vec<AgentEvent>,
    items: &[slim_tui::api::TodoItemView],
) {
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
    if st.tools.last_todos.as_deref() == Some(input.as_str()) {
        return;
    }
    st.tools.last_todos = Some(input.clone());
    st.tools.todo_steps += 1;
    let id = format!("slim-todo-{}", st.tools.todo_steps);
    out.push(AgentEvent::ToolStart {
        id: id.clone(),
        name: "todo_write".into(),
        input,
    });
    out.push(AgentEvent::ToolEnd {
        id,
        output: String::new(),
        is_error: false,
    });
}

pub(super) fn ask(
    st: &mut State,
    out: &mut Vec<AgentEvent>,
    request_id: InteractionRequestId,
    kind: AskKind,
    text: String,
    options: Vec<String>,
) {
    let id = request_id.0.to_string();
    st.asks.insert(
        id.clone(),
        Asked {
            request_id,
            kind,
            text: text.clone(),
            options: options.clone(),
        },
    );
    out.push(AgentEvent::Ask {
        id,
        kind,
        text,
        options,
    });
}

/// Resposta livre no tamanho que o Slim aceita (cortada numa fronteira de caractere); vazia vira
/// "não quis responder".
pub(super) fn fit_answer(text: &str) -> String {
    let max = slim_core::interaction::MAX_CUSTOM_ANSWER_BYTES;
    let cut = &text[..crate::text_util::floor_char_boundary(text, max)];
    if cut.trim().is_empty() {
        DECLINED.to_string()
    } else {
        cut.to_string()
    }
}

/// Traduz a resposta da pessoa no comando do Slim. Pergunta nunca é recusada (o agente ficaria
/// esperando): o que não é uma opção da lista vai como resposta livre. Permissão e informação
/// que não cabem no pedido recusam.
pub(super) fn answer(st: &mut State, id: &str, r: Reply) -> Option<UiCommand> {
    let asked = st.asks.remove(id)?;
    let request_id = asked.request_id.clone();
    let label = |i: usize| {
        asked
            .options
            .get(i)
            .map(|o| o.lines().next().unwrap_or("").to_string())
            .filter(|o| !o.trim().is_empty())
    };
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
            let answer = answer
                .or_else(|_| slim_core::QuestionAnswer::custom(DECLINED))
                .ok()?;
            UiCommand::AnswerQuestion { request_id, answer }
        }
        (AskKind::Input, Reply::Choice(i, t)) => UiCommand::AnswerInput {
            request_id,
            answer: label(i).unwrap_or(t),
        },
        (AskKind::Input, Reply::Text(t)) if !t.trim().is_empty() => UiCommand::AnswerInput {
            request_id,
            answer: t,
        },
        _ => UiCommand::Reject { request_id },
    };
    st.answered.insert(id.to_string(), asked);
    Some(command)
}
