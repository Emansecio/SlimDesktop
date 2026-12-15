use crate::app::*;
/// Categoria semântica de cada ferramenta dos agentes (sem alocar `String`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ToolKind {
    Read,
    Edit,
    Shell,
    ShellOutput,
    Search,
    Web,
    Subagent,
    CodeMode,
    CodeIntel,
    Mcp,
    Todo,
    Other,
}

impl ToolKind {
    pub(in crate::app) fn from_name(name: &str) -> Self {
        let mut buf = [0u8; 16];
        let key = if name.is_ascii() && name.len() <= buf.len() {
            for (dst, &src) in buf.iter_mut().zip(name.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            std::str::from_utf8(&buf[..name.len()]).ok()
        } else {
            None
        };
        match key {
            Some("read" | "readmany" | "readartifact" | "artifact_read" | "notebookread") => {
                Self::Read
            }
            Some(
                "edit" | "write" | "patch" | "patchmany" | "multiedit" | "apply_patch"
                | "notebookedit",
            ) => Self::Edit,
            Some("bash" | "exec" | "shell" | "command") => Self::Shell,
            Some("shell_job" | "bashoutput" | "job_output" | "bash_output") => Self::ShellOutput,
            Some("ls" | "grep" | "grepindex" | "glob" | "git" | "list" | "find" | "search") => {
                Self::Search
            }
            Some("fetch" | "webfetch" | "websearch" | "web_search") => Self::Web,
            Some("task" | "agent" | "subagent" | "subagent_control") => Self::Subagent,
            Some("codemode" | "batch_code") => Self::CodeMode,
            Some("code_intel" | "outlinemany" | "graph") => Self::CodeIntel,
            Some("mcp") => Self::Mcp,
            Some("todoread" | "todowrite" | "todo_write" | "update_plan" | "write_todos") => {
                Self::Todo
            }
            _ if name == "edição" || (!name.is_ascii() && name.to_lowercase() == "edição") => {
                Self::Edit
            }
            _ => Self::Other,
        }
    }

    fn meta(self) -> (&'static str, Option<(&'static str, &'static str)>) {
        match self {
            Self::Read => ("📄", Some(("Leu", "Lendo"))),
            Self::Edit => ("✏", Some(("Editou", "Editando"))),
            Self::Shell => (">_", Some(("Rodou", "Rodando"))),
            Self::ShellOutput => (">_", Some(("Leu a saída", "Lendo a saída"))),
            Self::Search => ("⌕", Some(("Buscou", "Buscando"))),
            Self::Web => ("🌐", Some(("Web", "Na web"))),
            Self::Subagent => ("◇", Some(("Subagente", "Subagente"))),
            Self::CodeMode => ("code", Some(("Executou programa", "Executando programa"))),
            Self::CodeIntel => ("⌕", Some(("Analisou", "Analisando"))),
            Self::Mcp => ("plug", Some(("Chamou", "Chamando"))),
            Self::Todo => ("☑", Some(("Tarefas", "Tarefas"))),
            Self::Other => ("•", None),
        }
    }

    pub(in crate::app) fn icon(self) -> &'static str {
        self.meta().0
    }

    pub(in crate::app) fn verb(self) -> Option<&'static str> {
        self.meta().1.map(|(v, _)| v)
    }

    pub(in crate::app) fn running_verb(self) -> Option<&'static str> {
        self.meta().1.map(|(_, r)| r)
    }

    pub(in crate::app) fn noun(self, n: usize) -> String {
        let (sg, pl) = match self {
            Self::Read | Self::Edit => ("arquivo", "arquivos"),
            Self::Shell => ("comando", "comandos"),
            Self::Search => ("busca", "buscas"),
            Self::CodeMode => ("programa", "programas"),
            Self::CodeIntel => ("análise", "análises"),
            Self::Mcp => ("ferramenta", "ferramentas"),
            _ => ("vez", "vezes"),
        };
        plural(n, sg, pl)
    }

    pub(in crate::app) fn is_explore(self) -> bool {
        matches!(self, Self::Read | Self::Search | Self::CodeIntel)
    }
}

/// Ícone e verbo de cada ferramenta dos agentes.
#[cfg(test)]
pub(in crate::app) fn tool_icon(name: &str) -> (&'static str, String) {
    let kind = ToolKind::from_name(name);
    (kind.icon(), kind.verb().unwrap_or(name).to_string())
}

/// O verbo de um passo ainda em andamento ("Leu" → "Lendo").
#[cfg(test)]
pub(in crate::app) fn running_verb(done: &str) -> &str {
    match done {
        "Leu" => "Lendo",
        "Leu a saída" => "Lendo a saída",
        "Editou" => "Editando",
        "Rodou" => "Rodando",
        "Buscou" => "Buscando",
        "Web" => "Na web",
        "Executou programa" => "Executando programa",
        "Analisou" => "Analisando",
        "Chamou" => "Chamando",
        other => other,
    }
}

/// Alvo curto de um passo para frases de andamento: o nome do arquivo (sem a pasta) ou o
/// começo do comando.
pub(in crate::app) fn short_target(input: &str) -> String {
    let sum = tool_summary(input);
    let sum = sum.trim();
    let looks_like_path = sum.contains('/') && !sum.contains(' ');
    let short = if looks_like_path {
        short_path_leaf(sum)
    } else {
        sum
    };
    elide_chars(short, 40)
}

/// O que o agente está fazendo agora, para a sidebar e o cabeçalho dos passos: o passo em
/// andamento ("Editando app.rs"), "Pensando" ou "Escrevendo a resposta". Olha só o turno atual.
pub(in crate::app) fn activity_label(msgs: &[Msg]) -> Option<String> {
    match msgs.last()? {
        Msg::Tool {
            name,
            input,
            output: None,
            ..
        } => {
            let verb = ToolKind::from_name(name).running_verb().unwrap_or(name);
            let target = short_target(input);
            Some(if target.is_empty() {
                verb.to_string()
            } else {
                format!("{verb} {target}")
            })
        }
        Msg::Thinking { .. } => Some("Pensando".to_string()),
        Msg::Assistant { .. } => Some("Escrevendo a resposta".to_string()),
        _ => None,
    }
}

/// O agente está preso numa chamada de subagente (`subagent` sem `background`, ou
/// `subagent_control` esperando): olha o lote de chamadas ainda abertas no fim do turno.
pub(in crate::app) fn awaits_subagents(msgs: &[Msg]) -> bool {
    msgs.iter()
        .rev()
        .take_while(|m| matches!(m, Msg::Tool { .. } | Msg::Status { .. }))
        .any(|m| matches!(m, Msg::Tool { name, output: None, .. } if ToolKind::from_name(name) == ToolKind::Subagent))
}

/// O que o agente está fazendo de fato. Fonte única do rótulo de atividade (cabeçalho dos
/// passos, sidebar) e do aviso de agente parado, para os dois nunca se contradizerem.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Doing {
    /// Preso numa chamada de subagente: quem trabalha são eles. `live` rodam, `paused` esperam
    /// a pessoa; os dois em zero quando o app não enxerga os subagentes desse agente.
    Delegating { live: usize, paused: usize },
    /// Um passo próprio aberto (comando, edição, leitura), com `parallel` subagentes ao lado.
    Step { label: String, parallel: usize },
    /// Entre passos: pensando, escrevendo ou esperando o provedor (`label` vazio = sem notícia).
    Model {
        label: Option<String>,
        parallel: usize,
    },
}

impl Doing {
    /// `live_activity`: a fase que o provedor informou por último, crua.
    pub(in crate::app) fn of(
        msgs: &[Msg],
        live_activity: Option<&str>,
        subs: crate::slim::SubagentPulse,
    ) -> Self {
        if awaits_subagents(msgs) {
            return Doing::Delegating {
                live: subs.live,
                paused: subs.paused,
            };
        }
        let label = activity_label(msgs);
        match (msgs.last(), label) {
            (Some(Msg::Tool { output: None, .. }), Some(label)) => Doing::Step {
                label,
                parallel: subs.live,
            },
            (_, label) => {
                let phase = live_activity
                    .map(friendly_live_activity)
                    .filter(|a| !a.is_empty());
                let chosen = match phase {
                    Some(ph) if ph != "O provedor está respondendo" => Some(ph),
                    generic => label.or(generic),
                };
                Doing::Model {
                    label: chosen,
                    parallel: subs.live,
                }
            }
        }
    }

    /// Todos os subagentes esperados estão pausados: a vez é da pessoa, não do agente.
    pub(in crate::app) fn waits_on_person(&self) -> bool {
        matches!(self, Doing::Delegating { live: 0, paused } if *paused > 0)
    }

    /// Rótulo curto de atividade ("Esperando 2 subagentes", "Rodando cargo test · 1 subagente em
    /// paralelo"); `None` quando não há nada a dizer além de "trabalhando".
    pub(in crate::app) fn label(&self) -> Option<String> {
        let (own, parallel) = match self {
            Doing::Delegating { live: 0, paused: 0 } => {
                return Some("Esperando o subagente".to_string());
            }
            Doing::Delegating { live: 0, paused } => {
                return Some(format!(
                    "Esperando você retomar {}",
                    plural(*paused, "subagente", "subagentes")
                ));
            }
            Doing::Delegating { live, paused } => {
                return Some(format!(
                    "Esperando {}",
                    plural(live + paused, "subagente", "subagentes")
                ));
            }
            Doing::Step { label, parallel } => (Some(label.as_str()), *parallel),
            Doing::Model { label, parallel } => (label.as_deref(), *parallel),
        };
        match (own, Self::beside(parallel)) {
            (Some(own), Some(side)) => Some(format!("{own} · {side}")),
            (Some(own), None) => Some(own.to_string()),
            (None, side) => side,
        }
    }

    pub(in crate::app) fn beside(parallel: usize) -> Option<String> {
        (parallel > 0).then(|| {
            format!(
                "{} em paralelo",
                plural(parallel, "subagente", "subagentes")
            )
        })
    }

    /// O que a lista de passos aberta ainda não mostra: a espera e os subagentes ao lado (o
    /// passo ou a fase do próprio agente já aparecem logo abaixo do cabeçalho).
    pub(in crate::app) fn beyond_steps(&self) -> Option<String> {
        match self {
            Doing::Delegating { .. } => self.label(),
            Doing::Step { parallel, .. } | Doing::Model { parallel, .. } => Self::beside(*parallel),
        }
    }

    /// Limite de silêncio (em segundos) antes de abrir o aviso, adaptado à fase real.
    /// Raciocínio profundo, geração de código/ferramentas grandes e compactação podem ficar
    /// legitimamente sem novos bytes por mais de 30 s sem que o modelo tenha travado.
    pub(in crate::app) fn stall_threshold_s(&self) -> f64 {
        match self {
            Doing::Delegating { .. } => 90.0,
            Doing::Step { .. } => 60.0,
            Doing::Model {
                label: Some(phase), ..
            } => {
                if phase.starts_with("Pensando")
                    || phase.starts_with("Escrevendo arquivo")
                    || phase.starts_with("Editando arquivo")
                    || phase.starts_with("Preparando")
                    || phase.starts_with("Resumindo")
                    || phase.starts_with("Aguardando")
                {
                    90.0
                } else if phase.starts_with("Escrevendo a resposta")
                    || phase.starts_with("Conectando")
                    || phase.starts_with("Esperando")
                    || phase.starts_with("Conexão aberta")
                    || phase.starts_with("O provedor está respondendo")
                {
                    60.0
                } else {
                    crate::watchdog::PROMPT_S
                }
            }
            Doing::Model { label: None, .. } => crate::watchdog::PROMPT_S,
        }
    }

    /// Título e detalhe do aviso de agente parado há `t` (já formatado), dizendo quem está calado.
    pub(in crate::app) fn stall_copy(&self, t: &str) -> (String, &'static str) {
        match self {
            Doing::Delegating { live, paused } => (
                if live + paused > 1 {
                    format!("Os subagentes não dão sinal há {t}")
                } else {
                    format!("O subagente não dá sinal há {t}")
                },
                "O agente espera o resultado deles e segue assim que terminarem. Esperar dá mais tempo; parar encerra o agente e o que ele abriu, e a conversa fica salva.",
            ),
            Doing::Step { label, .. } => (
                format!("{label}: sem saída há {t}"),
                "Um passo demorado pode ficar em silêncio até terminar. Esperar dá mais tempo; parar encerra o agente e o que ele abriu, e a conversa fica salva.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if ["Escrevendo arquivo", "Editando arquivo", "Preparando"]
                .iter()
                .any(|p| phase.starts_with(p)) =>
            {
                (
                    format!("{phase} há {t} (sem novos bytes)"),
                    "O modelo pode estar gerando um arquivo ou bloco grande de código antes de enviar. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
                )
            }
            Doing::Model {
                label: Some(phase), ..
            } if phase.starts_with("Pensando") => (
                format!("Pensando há {t} (sem novos trechos)"),
                "Modelos com raciocínio profundo podem ficar pensando por mais tempo antes de responder ou chamar ferramentas. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if phase.starts_with("Escrevendo a resposta") => (
                format!("Gerando resposta há {t} (sem novos trechos)"),
                "O modelo pode estar formulando o próximo bloco de texto ou código. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if phase.starts_with("Resumindo") => (
                format!("Resumindo o contexto há {t}"),
                "Conversas longas podem demorar mais para resumir o histórico. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if phase.starts_with("Aguardando") => (
                format!("{phase} há {t}"),
                "A execução está aguardando o intervalo pedido pelo provedor antes de tentar de novo. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
            ),
            Doing::Model {
                label: Some(phase), ..
            } if ["Conectando", "Esperando", "Conexão aberta"]
                .iter()
                .any(|p| phase.starts_with(p)) =>
            {
                (
                    format!("{phase} há {t}"),
                    "O provedor ainda não começou a enviar conteúdo; prompts grandes ou fila no servidor podem atrasar o início. Esperar dá mais tempo; parar encerra a execução e salva a conversa.",
                )
            }
            Doing::Model { .. } => (
                format!("O agente não manda nada há {t}"),
                "O provedor pode estar lento ou a conexão caiu sem avisar. Parar encerra o agente e o que ele abriu; a conversa fica salva.",
            ),
        }
    }
}

/// O fim do turno sem mais nada a dizer: com passos, nem linha ganha (o cabeçalho do bloco já diz).
pub(in crate::app) const DONE: &str = "Concluído";

/// Texto da linha de fim do turno. Com passos, o tempo e a contagem já estão no cabeçalho do
/// bloco ("Trabalhou por 48 s, 3 passos"): aqui sobra "Concluído" e o custo, se houver.
pub(in crate::app) fn done_label(text: &str, has_steps: bool) -> String {
    let Some(rest) = text.strip_prefix("Concluído: ") else {
        return text.to_string();
    };
    if !has_steps {
        return text.to_string();
    }
    let cost: Vec<&str> = rest
        .split(", ")
        .filter(|part| part.starts_with("US$"))
        .collect();
    if cost.is_empty() {
        DONE.to_string()
    } else {
        format!("{DONE}: {}", cost.join(", "))
    }
}

pub(in crate::app) fn is_edit_tool(name: &str) -> bool {
    ToolKind::from_name(name) == ToolKind::Edit
}

/// Pedido do agente na tela, esperando a pessoa.
pub(in crate::app) struct PendingAsk {
    pub(in crate::app) id: String,
    pub(in crate::app) kind: AskKind,
    pub(in crate::app) text: String,
    pub(in crate::app) options: Vec<String>,
    /// Resposta escrita (perguntas e informações).
    pub(in crate::app) draft: String,
}

/// Mensagens mandadas até as dicas de teclado da tela inicial saírem.
pub(in crate::app) const HINTS_UNTIL: u32 = 5;

/// Intervalo entre salvamentos com mudanças pendentes; maior com um agente escrevendo.
pub(in crate::app) const SAVE_EVERY: Duration = Duration::from_millis(1500);
pub(in crate::app) const SAVE_EVERY_RUNNING: Duration = Duration::from_secs(15);
/// Depois de uma gravação que falhou, quanto esperar para tentar de novo.
pub(in crate::app) const SAVE_RETRY: Duration = Duration::from_secs(30);

pub(in crate::app) fn rel_to_workspace(path: &Path, ws_dir: &Path, proj_path: &Path) -> String {
    path.strip_prefix(ws_dir)
        .or_else(|_| path.strip_prefix(proj_path))
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Tira do fim tokens de Markdown incompletos na janela de revelação do streaming (cerca parcial,
/// `#` sem título, link `[texto](url` sem fecho, ou `**`/`~~`/`` ` `` solto no fim) para não
/// piscar sintaxe crua por alguns quadros.
pub(in crate::app) fn sanitize_streaming_tail(text: &str) -> &str {
    // Descobre se estamos dentro de uma cerca de código aberta.
    let mut open_fence: Option<(u8, usize)> = None;
    let mut last_line_start = 0usize;
    let mut pos = 0usize;
    for chunk in text.split_inclusive('\n') {
        last_line_start = pos;
        pos += chunk.len();
        let t = chunk.trim_end_matches(['\r', '\n']).trim_start();
        let _ = step_fence(&mut open_fence, t);
    }
    if text.ends_with('\n') {
        return text;
    }
    let last_raw = &text[last_line_start..];
    let last = last_raw.trim();
    if let Some((och, olen)) = open_fence {
        // Dentro de cerca aberta: só esconde começo parcial da cerca de fechamento.
        if !last.is_empty() && last.len() < olen && last.bytes().all(|b| b == och) {
            return &text[..last_line_start];
        }
        return text;
    }
    // Fora de cerca: esconde começo parcial de cerca (` `` `, `~~`) ou título vazio (`###`).
    if !last.is_empty()
        && last.len() < 3
        && (last.chars().all(|c| c == '`') || last.chars().all(|c| c == '~'))
    {
        return &text[..last_line_start];
    }
    if !last.is_empty() && last.len() <= 6 && last.chars().all(|c| c == '#') {
        return &text[..last_line_start];
    }
    // Link incompleto `[rótulo](https://...` na última linha: segura até o `)` chegar.
    if let Some(mid_rel) = last_raw.rfind("](")
        && !last_raw[mid_rel + 2..].contains(')')
        && let Some(open_rel) = last_raw[..mid_rel].rfind('[')
    {
        return &text[..last_line_start + open_rel];
    }
    // Delimitador inline recém-aberto colado no fim (`text **` / `text ~~` / `text \``) ou com
    // palavra incompleta depois na mesma linha (`**imp` / `` `foo ``).
    for delim in ["***", "**", "~~", "`"] {
        if let Some(before) = text.strip_suffix(delim) {
            let prev_ws = before
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'));
            if prev_ws {
                return before;
            }
        }
    }
    if let Some(bt_rel) = last_raw.rfind('`') {
        let bt_count = last_raw.bytes().filter(|&b| b == b'`').count();
        if bt_count % 2 == 1 {
            return &text[..last_line_start + bt_rel];
        }
    }
    for delim in ["**", "~~"] {
        let matches: Vec<usize> = last_raw.match_indices(delim).map(|(idx, _)| idx).collect();
        if matches.len() % 2 == 1
            && let Some(&open_rel) = matches.last()
        {
            let before = &last_raw[..open_rel];
            if before
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
            {
                return &text[..last_line_start + open_rel];
            }
        }
    }
    if let Some(open_rel) = last_raw.rfind('[')
        && !last_raw[open_rel + 1..].contains(']')
        && last_raw.len() - open_rel <= 48
    {
        let start_rel = if open_rel > 0 && last_raw.as_bytes()[open_rel - 1] == b'!' {
            open_rel - 1
        } else {
            open_rel
        };
        return &text[..last_line_start + start_rel];
    }
    text
}

/// Primeira letra em minúscula ("Editando app.rs" → "editando app.rs").
pub(in crate::app) fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Um passo do agente como aparece na linha.
pub(in crate::app) struct StepRow<'a> {
    pub(in crate::app) glyph: &'a str,
    /// Verbo apagado: no presente enquanto roda ("Lendo"), no passado depois ("Leu").
    pub(in crate::app) verb: &'a str,
    /// O alvo em mono (o arquivo, o comando).
    pub(in crate::app) target: &'a str,
    /// Alvo que é frase, não código ("2 de 5 feitas"): na fonte do texto.
    pub(in crate::app) prose: bool,
    pub(in crate::app) error: bool,
    /// Erro de ferramenta já recuperado no mesmo turno: alerta âmbar discreto em vez de vermelho forte.
    pub(in crate::app) recovered: bool,
    pub(in crate::app) running: bool,
    pub(in crate::app) took: &'a str,
    /// Linhas acrescentadas e tiradas (edições).
    pub(in crate::app) stats: Option<(usize, usize)>,
    /// Entrada do passo novo (0→1): sobe 4 px e clareia.
    pub(in crate::app) enter: f32,
    /// Logo depois de terminar (1→0): um ✓ verde que dá lugar ao ícone do passo.
    pub(in crate::app) flash: f32,
    /// Recuo (os passos dentro de um grupo aberto ou filhos de Code Mode).
    pub(in crate::app) indent: f32,
    /// Um dado curto depois do alvo ("12 resultados").
    pub(in crate::app) note: Option<&'a str>,
    /// Quanto do passo mais demorado do bloco este levou (0 = sem barra).
    pub(in crate::app) share: f32,
    /// É o passo mais demorado do bloco.
    pub(in crate::app) slow: bool,
    /// Altura da linha (segue `ChatDensity::tool_row_h`).
    pub(in crate::app) row_h: f32,
    /// Seta discreta na margem esquerda para linhas recolhíveis (grupos e células Code Mode).
    pub(in crate::app) chevron: Option<f32>,
    /// Arquivo para atalho rápido `↗` no hover (abre no painel sem expandir o passo).
    pub(in crate::app) open_file: Option<&'a str>,
}

impl StepRow<'static> {
    /// Uma linha parada, já na tela e sem nada além do ícone e do verbo: a base das linhas simples.
    pub(in crate::app) const PLAIN: Self = StepRow {
        glyph: "",
        verb: "",
        target: "",
        prose: true,
        error: false,
        recovered: false,
        running: false,
        took: "",
        stats: None,
        enter: 1.0,
        flash: 0.0,
        indent: 0.0,
        note: None,
        share: 0.0,
        slow: false,
        row_h: 0.0,
        chevron: None,
        open_file: None,
    };
}

/// Colunas da linha de passo, a partir da borda dela: a seta dos grupos, o ícone e o texto. As
/// caixas de detalhe (saída, diff) abrem embaixo do ícone; a linha que explica uma falha, embaixo do texto.
pub(in crate::app) const STEP_CHEVRON_X: f32 = 6.0;
pub(in crate::app) const STEP_ICON_X: f32 = 22.0;
pub(in crate::app) const STEP_TEXT_X: f32 = 36.0;

/// Resposta de `tool_row`: distingue o clique na linha do clique no botão rápido de abrir arquivo.
pub(in crate::app) struct StepRowOut {
    pub(in crate::app) resp: egui::Response,
    pub(in crate::app) opened_file: bool,
}

/// Passo do agente: ícone, verbo, alvo, o que mudou (edições) e a duração logo depois do texto.
pub(in crate::app) fn tool_row(ui: &mut Ui, p: &Palette, step: StepRow) -> StepRowOut {
    let row_h = if step.row_h > 0.0 { step.row_h } else { 24.0 };
    let (slot, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("{} {}", step.verb, step.target),
        )
    });
    // Navegando com o teclado (↑ ↓), o passo em foco fica à vista.
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if !ui.is_rect_visible(slot) {
        return StepRowOut {
            resp,
            opened_file: false,
        };
    }
    let dy = if motion(ui.ctx(), 1.0) > 0.0 {
        (1.0 - step.enter) * 4.0
    } else {
        0.0
    };
    let mut r = slot.translate(Vec2::new(0.0, dy));
    r.min.x += step.indent;
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(slot.union(r)));
    ui.multiply_opacity(step.enter);
    let h = hover_anim(ui, &resp);
    if h > 0.0 {
        rect_fill(ui.painter(), r, theme::RADIUS_S, p.hover.gamma_multiply(h));
    }
    // Colunas fixas (seta → ícone → verbo): respiro limpo mesmo com `<>` (Code Mode).
    if let Some(open) = step.chevron {
        paint_chevron(
            ui.painter(),
            egui::pos2(r.left() + STEP_CHEVRON_X, r.center().y),
            open,
            p.text3.lerp_to_gamma(p.ink, h),
        );
    }
    let color = p.text2.lerp_to_gamma(p.ink, h);
    let icon = egui::pos2(r.left() + STEP_ICON_X, r.center().y);
    if step.running {
        spinner(ui, icon, 5.0, p.accent.gamma_multiply(0.9));
    } else if step.error {
        let (ig, ic) = if step.recovered {
            ("alert", p.warning)
        } else {
            ("fail", p.danger)
        };
        paint_icon(ui.painter(), icon, ig, theme::TIMELINE_ICON_SIZE, ic);
    } else {
        let ir = egui::Rect::from_center_size(icon, Vec2::splat(16.0));
        paint_glyph(
            ui.painter(),
            ir,
            step.glyph,
            color.gamma_multiply(1.0 - step.flash),
        );
        if step.flash > 0.0 {
            paint_icon(
                ui.painter(),
                icon,
                "ok",
                theme::TIMELINE_ICON_SIZE,
                p.success.gamma_multiply(step.flash),
            );
        }
    }
    let verb_c = p.text3.lerp_to_gamma(p.text2, h);
    let mut at = r.left() + STEP_TEXT_X;
    let vr = paint_elided(
        ui.painter(),
        egui::pos2(at, r.center().y),
        step.verb,
        FontId::proportional(theme::FS_SMALL),
        verb_c,
        r.right() - 10.0 - at,
    );
    at = vr.right() + 5.0;
    // O tempo e o que mudou ficam reservados no fim; o alvo corta antes deles.
    let font = FontId::proportional(theme::FS_CAPTION);
    let took_w = match (step.took.is_empty(), step.running) {
        (true, _) => 0.0,
        (false, true) => tabular_width(ui.painter(), step.took, &font),
        (false, false) => plain_width(ui.painter(), step.took, font.clone()),
    };
    let stats_text = step
        .stats
        .filter(|(a, d)| *a > 0 || *d > 0)
        .map(|(a, d)| (format!("+{a}"), format!("−{d}")));
    let stats_w = stats_text.as_ref().map_or(0.0, |(a, d)| {
        plain_width(ui.painter(), &format!("{a} {d}"), font.clone()) + 10.0
    });
    // A régua dos tempos: uma barra numa coluna fixa antes da coluna dos tempos (alinha de cima a baixo).
    const BAR_W: f32 = 28.0;
    const TIME_COL: f32 = 36.0;
    const RULER_MIN: f32 = 0.34;
    let ruler = step.share > 0.0 && !step.running && took_w > 0.0;
    let took_room = if took_w > 0.0 {
        took_w.max(if ruler { TIME_COL } else { 0.0 })
            + 10.0
            + if ruler { BAR_W + 8.0 } else { 0.0 }
    } else {
        0.0
    };
    let note_g = step.note.map(|n| {
        ui.painter()
            .layout_no_wrap(format!("· {n}"), font.clone(), p.text3)
    });
    let note_w = note_g.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let open_room = if step.open_file.is_some() {
        24.0 * egui::emath::easing::cubic_out(h)
    } else {
        0.0
    };
    if !step.target.is_empty() {
        let room = r.right() - 10.0 - took_room - stats_w - note_w - open_room - at;
        let tfont = if step.prose {
            FontId::proportional(theme::FS_SMALL)
        } else {
            FontId::monospace(theme::MONO_SMALL)
        };
        at = paint_elided(
            ui.painter(),
            egui::pos2(at, r.center().y),
            step.target,
            tfont,
            color,
            room,
        )
        .right();
    }
    if let Some((a, d)) = stats_text {
        let ar = paint_text(
            ui.painter(),
            egui::pos2(at + 10.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            &a,
            font.clone(),
            p.success,
        );
        at = paint_text(
            ui.painter(),
            egui::pos2(ar.right() + 4.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            &d,
            font.clone(),
            p.danger,
        )
        .right();
    }
    if let Some(g) = note_g {
        let x = at + 8.0;
        at = x + g.size().x;
        galley_mid_y(ui.painter(), x, r.center().y, g, p.text3);
    }
    let mut opened_file = false;
    if let Some(path) = step.open_file
        && h > 0.05
        && at + 22.0 <= r.right() - 10.0 - took_room
    {
        let btn_r =
            egui::Rect::from_center_size(egui::pos2(at + 14.0, r.center().y), Vec2::splat(18.0));
        let bresp = hand(ui.interact(btn_r, resp.id.with("abrir-arq"), Sense::click()))
            .on_hover_text(format!("Abrir {path} no painel"));
        let bh = anim(ui, bresp.id.with("h"), bresp.hovered());
        if bh > 0.0 {
            rect_fill(
                ui.painter(),
                btn_r,
                theme::RADIUS_S,
                p.border
                    .lerp_to_gamma(p.border_strong, 0.5)
                    .gamma_multiply(bh),
            );
        }
        paint_glyph(
            ui.painter(),
            btn_r,
            "↗",
            p.text3.lerp_to_gamma(p.ink, bh).gamma_multiply(h.max(bh)),
        );
        if bresp.clicked() {
            set_temp(ui.ctx(), file_request_id(), path.to_string());
            opened_file = true;
        }
        at = btn_r.right();
    }
    if took_w > 0.0 {
        // Numa coluna encostada à direita (a mesma do raciocínio): os tempos alinham de cima a baixo.
        let pos = egui::pos2((r.right() - 10.0 - took_w).max(at + 10.0), r.center().y);
        if step.running {
            paint_tabular(ui.painter(), pos, step.took, &font, p.text3);
        } else {
            // O mais demorado do bloco se destaca um tom acima dos outros.
            let c = if step.slow { p.text2 } else { p.text3 };
            paint_text(
                ui.painter(),
                pos,
                egui::Align2::LEFT_CENTER,
                step.took,
                font,
                c,
            );
        }
        // Antes do tempo, uma barra do tamanho do passo perto do mais demorado. Abaixo de um terço dele
        // ela viraria um tracinho que lê como hífen: a coluna fica vazia.
        if ruler && (step.slow || step.share >= RULER_MIN) {
            let right = r.right() - 10.0 - TIME_COL - 8.0;
            let w = BAR_W * step.share.min(1.0);
            let bar = egui::Rect::from_min_max(
                egui::pos2(right - w, r.center().y - 1.5),
                egui::pos2(right, r.center().y + 1.5),
            );
            rect_fill(
                ui.painter(),
                bar,
                theme::RADIUS_XXS,
                if step.slow { p.text3 } else { p.border_strong },
            );
        }
    }
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    StepRowOut { resp, opened_file }
}

/// A resposta `i` é narração: depois dela, ainda no mesmo turno, o agente deu outro passo ou
/// escreveu de novo. Para no próximo pedido da pessoa (e quase sempre na mensagem seguinte).
pub(in crate::app) fn is_narration(msgs: &[Msg], i: usize) -> bool {
    msgs.iter()
        .skip(i + 1)
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .any(|m| {
            matches!(
                m,
                Msg::Tool { .. } | Msg::Thinking { .. } | Msg::Assistant { .. }
            )
        })
}

/// Guarda uma linha do comando que roda (até 3, sem repetir a anterior).
pub(in crate::app) fn push_tail(tail: &mut Vec<String>, line: &str) {
    let line = line.trim();
    if line.is_empty() || tail.last().is_some_and(|l| l == line) {
        return;
    }
    if tail.len() == 3 {
        tail.remove(0);
    }
    tail.push(elide_chars(line, 200));
}

/// O que um grupo de passos iguais fez, contado ("6 arquivos", "3 comandos").
#[cfg(test)]
pub(in crate::app) fn run_noun(verb: &str, n: usize) -> String {
    match verb {
        "Leu" | "Editou" => plural(n, "arquivo", "arquivos"),
        "Rodou" => plural(n, "comando", "comandos"),
        "Buscou" => plural(n, "busca", "buscas"),
        "Executou programa" => plural(n, "programa", "programas"),
        "Analisou" => plural(n, "análise", "análises"),
        "Chamou" => plural(n, "ferramenta", "ferramentas"),
        _ => plural(n, "vez", "vezes"),
    }
}

/// Ferramenta de lista de tarefas (`TodoWrite`, `update_plan`, …).
pub(in crate::app) fn is_todo_tool(name: &str) -> bool {
    ToolKind::from_name(name) == ToolKind::Todo
}

/// Erro de ferramenta recuperado no mesmo turno (se o turno chegou à resposta final ou outro passo
/// subsequente completou sem erro).
pub(in crate::app) fn step_is_recovered(steps: &[Msg], k: usize, turn_recovered: bool) -> bool {
    turn_recovered
        || steps.get(k + 1..).unwrap_or(&[]).iter().any(|m| {
            matches!(
                m,
                Msg::Tool {
                    output: Some(_),
                    is_error: false,
                    ..
                }
            )
        })
}

/// Reconhece se `child_id` pertence à célula `codemode` de `parent_id`, tanto no formato real
/// emitido pelo `slim-core` (`"{batch_id}:{parent_id}:{seq}"`) quanto em mocks (`"{parent_id}:{seq}"`).
pub(in crate::app) fn is_codemode_child_id(parent_id: &str, child_id: &str) -> bool {
    let Some((head, _seq)) = child_id.rsplit_once(':') else {
        return false;
    };
    head == parent_id
        || head
            .strip_suffix(parent_id)
            .is_some_and(|prefix| prefix.ends_with(':'))
}

/// Quantos passos filhos imediatos pertencem a uma célula `codemode`.
pub(in crate::app) fn codemode_children(steps: &[Msg], parent_idx: usize) -> usize {
    let Some(Msg::Tool { id, name, .. }) = steps.get(parent_idx) else {
        return 0;
    };
    if !(name.eq_ignore_ascii_case("codemode") || name.eq_ignore_ascii_case("batch_code"))
        || id.is_empty()
    {
        return 0;
    }
    steps[parent_idx + 1..]
        .iter()
        .take_while(|m| matches!(m, Msg::Tool { id: cid, .. } if is_codemode_child_id(id, cid)))
        .count()
}

pub(in crate::app) fn short_path_leaf(path: &str) -> &str {
    path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(path)
}

/// Rótulo humano curto para uma célula `codemode` sem filhos (ex.: erro de sintaxe ao tentar editar).
pub(in crate::app) fn codemode_script_label(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let quote_after = |needle: &str| -> Option<String> {
        let idx = trimmed.find(needle)?;
        let rest = trimmed[idx + needle.len()..].trim_start();
        let q = rest.chars().next()?;
        if q != '"' && q != '\'' {
            return None;
        }
        let inner = &rest[q.len_utf8()..];
        let end = inner.find(q)?;
        let val = inner[..end].trim();
        (!val.is_empty()).then(|| val.to_string())
    };
    if (trimmed.contains("slim.patch") || trimmed.contains("slim.edit"))
        && let Some(p) = quote_after("path:")
    {
        return Some(format!("patch em {}", short_path_leaf(&p)));
    }
    if trimmed.contains("slim.write")
        && let Some(p) = quote_after("path:")
    {
        return Some(format!("escrever {}", short_path_leaf(&p)));
    }
    if trimmed.contains("slim.shell")
        && let Some(c) = quote_after("command:")
    {
        return Some(elide_chars(&c, 48));
    }
    None
}

/// Resumo legível dos filhos de uma célula `codemode` (ex.: "3 chamadas (leu, buscou, MCP)" ou
/// "editou app.rs, rodou cargo test theme").
pub(in crate::app) fn codemode_summary(
    children: &[Msg],
    summary_of: impl Fn(usize, &str, &str) -> String,
) -> String {
    let tag_of = |k: ToolKind| match k {
        ToolKind::Read => "leu",
        ToolKind::Search => "buscou",
        ToolKind::CodeIntel => "analisou",
        ToolKind::Edit => "editou",
        ToolKind::Shell => "rodou",
        ToolKind::Mcp => "MCP",
        ToolKind::Web => "web",
        _ => "outro",
    };
    if children.len() <= 2 {
        let mut parts = Vec::new();
        for (j, m) in children.iter().enumerate() {
            let Msg::Tool { name, input, .. } = m else {
                continue;
            };
            let kind = ToolKind::from_name(name);
            let sum = summary_of(j, name, input);
            let piece = match kind {
                ToolKind::Read if !sum.is_empty() => format!("leu {}", short_path_leaf(&sum)),
                ToolKind::Read => "leu arquivo".into(),
                ToolKind::Edit if !sum.is_empty() => format!("editou {}", short_path_leaf(&sum)),
                ToolKind::Edit => "editou arquivo".into(),
                ToolKind::Shell if !sum.is_empty() => format!("rodou {}", elide_chars(&sum, 28)),
                ToolKind::Shell => "rodou comando".into(),
                ToolKind::Mcp => "chamou MCP".into(),
                ToolKind::Web => "consultou a web".into(),
                ToolKind::Search | ToolKind::CodeIntel => tag_of(kind).into(),
                _ => kind.verb().unwrap_or(name).to_lowercase(),
            };
            parts.push(piece);
        }
        if !parts.is_empty() {
            return parts.join(", ");
        }
    }
    let mut tags: Vec<&'static str> = Vec::new();
    for m in children {
        if let Msg::Tool { name, .. } = m {
            let tag = tag_of(ToolKind::from_name(name));
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    let head = plural(children.len(), "chamada", "chamadas");
    if tags.is_empty() {
        head
    } else {
        format!("{head} ({})", tags.join(", "))
    }
}

/// Grupos semânticos na timeline de passos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum SmartGroup {
    /// Célula `codemode` seguida de seus filhos (`parent_id:*`).
    CodeMode { children: usize },
    /// 2+ edições seguidas sem erro no mesmo arquivo.
    SameFileEdit { len: usize, file: String },
    /// 2+ passos de exploração seguidos (leitura, busca, análise) sem erro.
    Explore {
        len: usize,
        reads: usize,
        searches: usize,
        analyses: usize,
    },
    /// 2+ passos homogêneos seguidos de outro tipo.
    Homogeneous { len: usize },
}

/// Agrupa passos semânticos preservando a ordem cronológica e o aninhamento de `codemode`.
pub(in crate::app) fn smart_step_groups(
    steps: &[Msg],
    hidden_mask: &[bool],
    single_file_of: impl Fn(usize, &str, &str) -> Option<String>,
) -> Vec<(usize, SmartGroup)> {
    let is_hidden = |idx: usize| hidden_mask.get(idx).copied().unwrap_or(false);
    let finished_ok = |idx: usize| -> Option<(&str, &str, ToolKind)> {
        if is_hidden(idx) {
            return None;
        }
        match steps.get(idx)? {
            Msg::Tool {
                name,
                input,
                output: Some(_),
                is_error: false,
                ..
            } if !is_todo_tool(name) => {
                Some((name.as_str(), input.as_str(), ToolKind::from_name(name)))
            }
            _ => None,
        }
    };
    let run_len =
        |start: usize, take: &mut dyn FnMut(usize, &str, &str, ToolKind) -> bool| -> usize {
            let mut len = 0;
            while start + len < steps.len() {
                let idx = start + len;
                if codemode_children(steps, idx) > 0 {
                    break;
                }
                let Some((n2, i2, k2)) = finished_ok(idx) else {
                    break;
                };
                if !take(idx, n2, i2, k2) {
                    break;
                }
                len += 1;
            }
            len
        };
    let mut out = Vec::new();
    let mut k = 0;
    while k < steps.len() {
        if is_hidden(k) {
            k += 1;
            continue;
        }
        let cm = codemode_children(steps, k);
        if cm > 0 {
            out.push((k, SmartGroup::CodeMode { children: cm }));
            k += 1 + cm;
            continue;
        }
        let Some((name, input, kind)) = finished_ok(k) else {
            k += 1;
            continue;
        };
        if kind == ToolKind::CodeMode {
            k += 1;
            continue;
        }
        // 1. Edições seguidas no mesmo arquivo (≥2).
        if kind == ToolKind::Edit
            && let Some(file) = single_file_of(k, name, input)
        {
            let len = 1 + run_len(k + 1, &mut |idx, n2, i2, k2| {
                k2 == ToolKind::Edit
                    && single_file_of(idx, n2, i2).as_deref() == Some(file.as_str())
            });
            if len >= 2 {
                out.push((k, SmartGroup::SameFileEdit { len, file }));
                k += len;
                continue;
            }
        }
        // 2. Sequência mista ou homogênea de exploração (≥2 leituras/buscas/análises).
        if kind.is_explore() {
            let (mut reads, mut searches, mut analyses) = (0, 0, 0);
            let len = run_len(k, &mut |_, _, _, k2| {
                if !k2.is_explore() {
                    return false;
                }
                match k2 {
                    ToolKind::Read => reads += 1,
                    ToolKind::Search => searches += 1,
                    ToolKind::CodeIntel => analyses += 1,
                    _ => {}
                }
                true
            });
            if len >= 2 {
                out.push((
                    k,
                    SmartGroup::Explore {
                        len,
                        reads,
                        searches,
                        analyses,
                    },
                ));
                k += len;
                continue;
            }
        }
        // 3. Sequência homogênea de outros passos (≥2).
        let len = 1 + run_len(k + 1, &mut |_, n2, _, k2| {
            k2 != ToolKind::CodeMode && k2 == kind && (kind != ToolKind::Other || n2 == name)
        });
        if len >= 2 {
            out.push((k, SmartGroup::Homogeneous { len }));
            k += len;
            continue;
        }
        k += 1;
    }
    out
}

/// Resumo curto dos passos ocultos no topo de um trabalho longo (ex.: "3 leituras, 2 buscas").
pub(in crate::app) fn hidden_steps_summary(steps: &[Msg]) -> String {
    let (mut reads, mut searches, mut edits, mut shells) = (0usize, 0usize, 0usize, 0usize);
    for m in steps {
        let Msg::Tool { name, .. } = m else { continue };
        match ToolKind::from_name(name) {
            ToolKind::Read => reads += 1,
            ToolKind::Search | ToolKind::CodeIntel => searches += 1,
            ToolKind::Edit => edits += 1,
            ToolKind::Shell => shells += 1,
            _ => {}
        }
    }
    [
        (reads, "leitura", "leituras"),
        (searches, "busca", "buscas"),
        (edits, "edição", "edições"),
        (shells, "comando", "comandos"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, sg, pl)| plural(n, sg, pl))
    .collect::<Vec<_>>()
    .join(", ")
}

/// Quantos resultados uma busca do Slim achou: as linhas de acerto ("12: texto", com ou sem
/// "[padrão N] " antes) ou, numa lista de arquivos, as linhas da lista. `None`: não deu para ler.
pub(in crate::app) fn search_hits(output: &str) -> Option<usize> {
    if output.contains("[no matches") {
        return Some(0);
    }
    let hit = |l: &str| {
        let l = if l.starts_with('[') {
            l.split_once("] ").map_or(l, |(_, r)| r)
        } else {
            l
        };
        let digits = l.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && l[digits..].starts_with(':')
    };
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let hits = lines.iter().filter(|l| hit(l)).count();
    if hits > 0 {
        return Some(hits);
    }
    // Lista de arquivos (glob, list): as linhas que não são aviso entre colchetes.
    let listed = lines.iter().filter(|l| !l.starts_with('[')).count();
    (listed > 0).then_some(listed)
}

/// Pedido de correção de um passo que falhou: o comando e o fim da saída (até 40 linhas).
pub(in crate::app) fn fix_request_text(target: &str, output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let tail = lines[lines.len().saturating_sub(40)..].join("\n");
    let what = target.trim_end_matches('…');
    format!("O passo `{what}` falhou:\n```\n{tail}\n```\nVeja o que deu errado e corrija.")
}

/// Pedido de "Pedir para corrigir" (o passo que falhou); quem desenha a conversa manda.
pub(in crate::app) fn fix_request_id() -> Id {
    Id::unique("pedir-para-corrigir")
}

/// Que tipo de erro é, pelo texto: muda a ação que o cartão oferece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) enum ErrorKind {
    /// Sem login ou chave recusada: conectar o provedor.
    Login,
    /// Limite de uso (429): tentar de novo depois de tantos segundos.
    Limit(u64),
    /// A conversa passou da janela do modelo: resumir.
    Context,
    SafetyFilter,
    Other,
}

pub(in crate::app) fn error_kind(text: &str) -> ErrorKind {
    let low = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    // Um código HTTP solto ("401"), não dentro de outro número ("1401").
    let code = |c: &str| {
        low.match_indices(c).any(|(at, _)| {
            let before = low[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_ascii_digit());
            let after = low[at + c.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !ch.is_ascii_digit());
            before && after
        })
    };
    if code("401")
        || any(&[
            "unauthorized",
            "invalid api key",
            "invalid_api_key",
            "invalid x-api-key",
            "authentication",
            "não está conectado",
            "sem login",
            "not logged in",
            "faça login",
            "token expirado",
            "expired token",
        ])
    {
        return ErrorKind::Login;
    }
    if code("429")
        || code("529")
        || any(&[
            "rate limit",
            "rate_limit",
            "too many requests",
            "quota",
            "limite de uso",
            "overloaded",
        ])
    {
        return ErrorKind::Limit(retry_after_secs(&low).unwrap_or(20));
    }
    if any(&[
        "context length",
        "context window",
        "context_length",
        "maximum context",
        "too many tokens",
        "prompt is too long",
        "janela de contexto",
    ]) {
        return ErrorKind::Context;
    }
    if any(&[
        "content safety",
        "safety filter",
        "safety filters",
        "blocked by gemini",
        "blocked by policy",
        "policy violation",
        "content_policy",
        "filtered by",
        "refused by",
    ]) {
        return ErrorKind::SafetyFilter;
    }
    ErrorKind::Other
}

/// O tempo de espera que o provedor pediu ("retry after 30", "try again in 12s"), até 5 min.
pub(in crate::app) fn retry_after_secs(low: &str) -> Option<u64> {
    [
        "retry after ",
        "retry-after: ",
        "retry-after ",
        "try again in ",
        "tente de novo em ",
        "tente novamente em ",
    ]
    .iter()
    .find_map(|cue| {
        let rest = &low[low.find(cue)? + cue.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let n: u64 = digits.parse().ok()?;
        // "500ms" não é segundo.
        (!rest[digits.len()..].trim_start().starts_with("ms")).then_some(n.clamp(1, 300))
    })
}

/// O erro para colar numa issue: o texto inteiro, o modelo, quando e a versão do app.
pub(in crate::app) fn error_report(
    text: &str,
    model: &str,
    at_ms: u64,
    now: u64,
    offset: i64,
) -> String {
    let mut out = format!(
        "Erro no Slim Desktop {}\n\n{}\n",
        env!("CARGO_PKG_VERSION"),
        text.trim()
    );
    if !model.is_empty() {
        out.push_str(&format!("\nModelo: {model}"));
    }
    if at_ms > 0 {
        out.push_str(&format!(
            "\nQuando: {}, {}",
            store::day_label(at_ms, now, offset),
            store::clock(at_ms, offset)
        ));
    }
    out
}

/// A mensagem `i` é onde entra o "Novas mensagens" (que começa em `f`): já passou de `f` ou
/// abre o bloco de passos onde `f` cai.
pub(in crate::app) fn starts_new(msgs: &[Msg], i: usize, f: usize) -> bool {
    f <= i
        || msgs.get(i..=f).is_some_and(|run| {
            run.iter()
                .all(|m| matches!(m, Msg::Tool { .. } | Msg::Thinking { .. }))
        })
}

/// "Novas mensagens": um divisor na cor de destaque, no lugar onde a pessoa parou de ler.
pub(in crate::app) fn new_separator(ui: &mut Ui, p: &Palette) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Novas mensagens"));
    let g = ui.painter().layout_no_wrap(
        "Novas mensagens".into(),
        theme::medium(theme::FS_CAPTION),
        p.accent,
    );
    let y = r.center().y;
    ui.painter().hline(
        r.left()..=r.right() - g.size().x - 12.0,
        y,
        Stroke::new(1.0, p.accent.gamma_multiply(0.5)),
    );
    galley_mid_y(ui.painter(), r.right() - g.size().x, y, g, p.accent);
}

/// Resposta longa o bastante para ganhar índice e "Recolher": mais de 60 linhas ou 24 blocos.
pub(in crate::app) fn long_reply(text: &str, blocks: &[MdBlock]) -> bool {
    blocks.len() > 24 || text.lines().count() > 60
}

/// Até onde vai uma resposta recolhida: antes do segundo título ou nos 6 primeiros blocos.
pub(in crate::app) fn fold_cut(blocks: &[MdBlock]) -> usize {
    let second_head = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, MdBlock::Heading { .. }))
        .nth(1)
        .map(|(k, _)| k);
    second_head.unwrap_or(6).clamp(1, 6).min(blocks.len())
}

/// Onde `markdown_lite_blocks` anota a altura de cada título, quando alguém pediu.
pub(in crate::app) fn heading_sink_id() -> Id {
    Id::unique("titulos-anotados")
}

/// Quando a resposta `i` terminou de chegar: a hora do que veio logo depois dela no mesmo turno
/// (um passo, o raciocínio, a linha do fim). A resposta não guarda a própria hora.
pub(in crate::app) fn reply_time(msgs: &[Msg], i: usize) -> Option<u64> {
    msgs.iter()
        .skip(i + 1)
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .find_map(|m| match m {
            Msg::Tool { started_ms: at, .. }
            | Msg::Thinking { at_ms: at, .. }
            | Msg::Status { at_ms: at, .. }
                if *at > 0 =>
            {
                Some(*at)
            }
            _ => None,
        })
}

/// "às 14:32" no mesmo dia; "ontem, 14:32" (ou a data) antes.
pub(in crate::app) fn when_label(at: u64, now: u64, offset: i64) -> String {
    let clock = store::clock(at, offset);
    if store::local_day(at, offset) == store::local_day(now, offset) {
        format!("às {clock}")
    } else {
        format!(
            "{}, {clock}",
            store::day_label(at, now, offset).to_lowercase()
        )
    }
}

/// Rótulo de quem respondeu a um turno: "Slim" quando foi o modelo de agora (já visível no
/// seletor do campo), "Slim · Modelo" quando foi outro.
pub(in crate::app) fn answer_label(model: &str, current: &str) -> String {
    if model == current {
        "Slim".to_string()
    } else {
        format!("Slim · {model}")
    }
}

/// O pedido `i` foi com outro modelo que o pedido anterior (os dois com modelo): o nome do novo.
pub(in crate::app) fn model_switch(msgs: &[Msg], i: usize) -> Option<&str> {
    let Msg::User { model, .. } = msgs.get(i)? else {
        return None;
    };
    if model.is_empty() {
        return None;
    }
    let before = msgs[..i].iter().rev().find_map(|m| match m {
        Msg::User { model, .. } if !model.is_empty() => Some(model.as_str()),
        _ => None,
    })?;
    (before != model).then_some(model.as_str())
}

/// Começo de uma mensagem longa da pessoa (10 linhas ou 700 letras, cortando num espaço), ou
/// Prefixo interno de um divisor discreto de troca de modo registrado na timeline.
pub(in crate::app) const MODE_SWITCH_PREFIX: &str = "\u{0}modo:";

pub(in crate::app) fn mode_switch_label(text: &str) -> Option<&str> {
    text.strip_prefix(MODE_SWITCH_PREFIX)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Linha que não é o fim do turno: o que foi junto com a mensagem ou o aviso de um job.
pub(in crate::app) fn is_aside(text: &str) -> bool {
    job_notice(text).is_some()
        || attachment_items(text).is_some()
        || mode_switch_label(text).is_some()
}

/// Indica se a troca entre `from` e `to` merece sugerir uma conversa nova com contexto herdado:
/// só ao cruzar a fronteira `Code Mode ↔ outro modo` numa conversa que já tem ferramentas ou jobs.
pub(in crate::app) fn should_suggest_mode_handoff(
    from: Autonomy,
    to: Autonomy,
    has_tools: bool,
    jobs: usize,
) -> bool {
    (from == Autonomy::Code) != (to == Autonomy::Code) && (has_tools || jobs > 0)
}

/// Torna os rótulos vivos de fase do provedor mais humanos e remove o " · 0 B" inicial enquanto
/// os primeiros bytes da ferramenta ainda estão chegando.
pub(in crate::app) fn friendly_live_activity(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_suffix(" · 0 B").unwrap_or(trimmed);
    for prefix in [
        "Preparando ferramenta · write_file",
        "Preparando ferramenta · write",
    ] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            return format!("Escrevendo arquivo{rest}");
        }
    }
    for prefix in [
        "Preparando ferramenta · multi_edit",
        "Preparando ferramenta · apply_patch",
        "Preparando ferramenta · patch",
        "Preparando ferramenta · edit",
    ] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            return format!("Editando arquivo{rest}");
        }
    }
    for prefix in [
        "Preparando ferramenta · shell",
        "Preparando ferramenta · bash",
    ] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            return format!("Preparando comando{rest}");
        }
    }
    stripped.to_string()
}

/// Fase viva exibida no shimmer do bloco de trabalho, preservando as fases reais de rede/TTFT
/// (`Conectando…` -> `Esperando primeiro byte…` -> `Conexão aberta…`) e delegando a fase
/// genérica de resposta ao estado padrão ("Pensando…").
pub(in crate::app) fn work_live_phase(raw: &str) -> Option<String> {
    let a = raw.trim();
    if a.is_empty() || a == "O provedor está respondendo" {
        return None;
    }
    let clean = if a == "Conectando ao provedor" {
        "Conectando".to_string()
    } else if a.starts_with("Esperando o primeiro byte") {
        "Esperando primeiro byte".to_string()
    } else if a.starts_with("Conexão aberta") {
        "Conexão aberta".to_string()
    } else {
        friendly_live_activity(a)
    };
    let base = clean.trim_end_matches(['.', '…']);
    (!base.is_empty()).then(|| format!("{base}…"))
}

/// Fase viva que deve aparecer logo abaixo de uma narração `Msg::Assistant` enquanto o agente já
/// partiu para escrever um arquivo, preparar um programa/ferramenta ou pensar.
pub(in crate::app) fn live_post_assistant_phase(activity: Option<&String>) -> Option<String> {
    let a = activity?.trim();
    if a.is_empty() || a == "O provedor está respondendo" {
        return None;
    }
    let friendly = friendly_live_activity(a);
    if friendly.starts_with("Preparando")
        || friendly.starts_with("Escrevendo arquivo")
        || friendly.starts_with("Editando arquivo")
        || friendly.starts_with("Pensando")
        || friendly.starts_with("Resumindo")
        || friendly.starts_with("Aguardando")
        || friendly.starts_with("Conectando")
        || friendly.starts_with("Esperando")
        || friendly.starts_with("Conexão aberta")
    {
        return Some(friendly);
    }
    None
}

/// Marca, no endereço de um link do texto, um arquivo do projeto (não sai de dentro do app).
pub(in crate::app) const FILE_LINK: &str = "\u{0}arquivo:";

/// Pedido para abrir um arquivo no painel (de um `caminho` no texto ou de um bloco de código);
/// quem desenha a conversa atende.
pub(in crate::app) fn file_request_id() -> Id {
    Id::unique("abrir-arquivo-do-texto")
}

/// O `código` é um caminho de arquivo ("src/app.rs", "Cargo.toml", "src/a.rs:42",
/// "/Users/…/file.md#L10-L20"): devolve o caminho sem a linha/âncora. Precisa de uma barra ou de
/// uma extensão conhecida ("self.store" não é).
pub(in crate::app) fn file_ref(code: &str) -> Option<&str> {
    let s = code.trim();
    if s.is_empty() || s.len() > 512 || s.contains("://") {
        return None;
    }
    let abs_like = s.starts_with('/') || s.starts_with("~/");
    if !s
        .chars()
        .all(|c| c.is_alphanumeric() || "/._-@+:#~".contains(c) || (abs_like && c == ' '))
    {
        return None;
    }
    // Sem o "#L42" / "#L10-L20" do fim.
    let mut path = s.split_once('#').map_or(s, |(head, _)| head);
    // Sem o ":42" (ou ":42:7") do fim.
    for _ in 0..2 {
        if let Some((head, n)) = path.rsplit_once(':')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            path = head;
        }
    }
    if path.contains(':') || path.ends_with('/') || path.starts_with('@') {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let ext_ok = ext_meta(&ext.to_ascii_lowercase()).3;
    let looks = !stem.is_empty()
        && (ext_ok
            || (path.contains('/')
                && (1..=6).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())));
    looks.then_some(path)
}

/// Converte o destino de um link Markdown (`file:///…` ou caminho de arquivo) em `FILE_LINK`.
pub(in crate::app) fn file_link_url(target: &str) -> Option<String> {
    let raw = target.trim();
    let decoded = if let Some(rest) = raw.strip_prefix("file://") {
        rest.replace("%20", " ")
    } else {
        raw.to_string()
    };
    file_ref(&decoded).map(|p| format!("{FILE_LINK}{p}"))
}

/// A linha de informação de um bloco de código ("rust", "rust:src/app.rs", "src/app.rs"): a
/// linguagem e o arquivo, se vier um.
pub(in crate::app) fn code_info(info: &str) -> (&str, Option<&str>) {
    let info = info.trim();
    if let Some((lang, path)) = info.split_once(':')
        && let Some(f) = file_ref(path)
    {
        return (lang, Some(f));
    }
    match file_ref(info) {
        Some(f) => (f.rsplit('.').next().unwrap_or(""), Some(f)),
        None => (info, None),
    }
}

/// O que dizer embaixo de um passo que falhou, sem abri-lo: o código de saída do shell
/// ("exit 1") e a linha que explica. Procura primeiro uma linha de erro (no stderr, depois no
/// resto); sem nenhuma, fica a última do stderr ou a primeira de uma mensagem solta.
/// `failure_line` de um passo. O programa do modo Code que falhou abre com um recado para o
/// modelo ("codemode failed after N tool call(s); …"): a linha que explica é o erro depois dele,
/// como o terminal mostra.
pub(in crate::app) fn step_failure(name: &str, output: &str) -> (Option<String>, Option<String>) {
    if matches!(name, "codemode" | "batch_code") {
        let why = slim_tui::api::tool_output_preview(name, output);
        let why = why.trim();
        return (None, (!why.is_empty()).then(|| elide_chars(why, 200)));
    }
    failure_line(output)
}

/// O que o programa do modo Code devolveu, curto, para a linha dele: o `return` ou, se ele não
/// devolveu nada, a primeira linha do console (a prévia do terminal). Nada com "null" ou vazio.
pub(in crate::app) fn program_note(output: &str) -> Option<String> {
    let preview = slim_tui::api::tool_output_preview("codemode", output);
    let preview = preview.trim();
    (!matches!(preview, "" | "null" | "undefined")).then(|| elide_chars(preview, 60))
}

pub(in crate::app) fn failure_line(output: &str) -> (Option<String>, Option<String>) {
    #[derive(PartialEq)]
    enum Part {
        Loose,
        Out,
        Err,
    }
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .peekable();
    let code = lines
        .next_if(|l| {
            l.strip_prefix("exit ")
                .is_some_and(|n| n.trim_start_matches('-').parse::<u32>().is_ok())
        })
        .map(str::to_string);
    let mut part = Part::Loose;
    let (mut loose, mut out, mut err) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        // "stderr:" pode vir colado na última linha do stdout.
        let (body, next) = match line {
            "stdout:" => ("", Some(Part::Out)),
            "stderr:" => ("", Some(Part::Err)),
            l if l.ends_with("stderr:") => {
                (l.trim_end_matches("stderr:").trim_end(), Some(Part::Err))
            }
            l => (l, None),
        };
        if !body.is_empty() && !body.starts_with("capture_complete=") {
            match part {
                Part::Loose => loose.push(body),
                Part::Out => out.push(body),
                Part::Err => err.push(body),
            }
        }
        if let Some(n) = next {
            part = n;
        }
    }
    // "erro" pega "error" também.
    const MARKS: [&str; 8] = [
        "erro",
        "fatal",
        "panic",
        "failed",
        "falhou",
        "denied",
        "not found",
        "err!",
    ];
    let is_error = |l: &str| {
        let low = l.to_lowercase();
        MARKS.iter().any(|m| low.contains(m))
    };
    let why = err
        .iter()
        .find(|l| is_error(l))
        .or_else(|| loose.iter().find(|l| is_error(l)))
        .or_else(|| out.iter().find(|l| is_error(l)))
        .or_else(|| err.last())
        .or_else(|| loose.first())
        .or_else(|| out.last())
        .map(|l| elide_chars(l, 200));
    (code, why)
}

/// Aviso de um comando que o agente deixou em segundo plano, como o Slim manda ("shell-183 ·
/// Pertence ao bloco contíguo de trabalho do agente (ferramenta, pensamento ou job em 2º plano).
pub(in crate::app) fn is_work_item(m: &Msg) -> bool {
    matches!(m, Msg::Tool { .. } | Msg::Thinking { .. })
        || matches!(m, Msg::Status { is_error: false, text, .. } if job_notice(text).is_some())
}

/// O status `i` leva o cartão de mudanças do turno: ele está no bloco de status que fecha o
/// turno (só status até o próximo pedido) e é o "Concluído" desse bloco ou, sem um, o primeiro
/// que não é erro nem aviso (e, sem nenhum desses, o primeiro erro). Com o agente ainda rodando, só o "Concluído" leva: um aviso no
/// meio do turno não vira o cabeçalho do cartão.
pub(in crate::app) fn hosts_changes_card(msgs: &[Msg], i: usize, running: bool) -> bool {
    let fits = |m: &Msg| matches!(m, Msg::Status { text, is_error: false, .. } if !is_aside(text));
    let err = |m: &Msg| matches!(m, Msg::Status { is_error: true, .. });
    if !msgs.get(i).is_some_and(|m| fits(m) || err(m)) {
        return false;
    }
    let is_status = |m: &&Msg| matches!(m, Msg::Status { .. });
    let end = i + msgs[i..].iter().take_while(is_status).count();
    if msgs
        .get(end)
        .is_some_and(|m| !matches!(m, Msg::User { .. }))
    {
        return false;
    }
    let begin = i - msgs[..i].iter().rev().take_while(is_status).count();
    let run = &msgs[begin..end];
    let done = run.iter().position(|m| {
        fits(m) && matches!(m, Msg::Status { text, .. } if text.starts_with("Concluído"))
    });
    match done {
        Some(k) => begin + k == i,
        None if running && end == msgs.len() => false,
        // Sem um fim que não seja erro, o erro leva: os arquivos mudados não somem.
        None => run
            .iter()
            .position(fits)
            .or_else(|| run.iter().position(err))
            .is_some_and(|k| begin + k == i),
    }
}

/// Título do bloco de passos. Sem tempo para dizer (menos de 1 s), só a contagem; sem passo de
/// ferramenta, o bloco foi só raciocínio.
pub(in crate::app) fn work_title(
    active: bool,
    secs: Option<u64>,
    tools: usize,
    doing: Option<&str>,
) -> String {
    let secs = secs.filter(|s| *s > 0);
    match (active, secs, doing) {
        (true, Some(s), Some(a)) => format!("Trabalhando há {}: {a}", fmt_secs(s)),
        (true, Some(s), None) => format!("Trabalhando há {}", fmt_secs(s)),
        (true, None, Some(a)) => format!("Trabalhando: {a}"),
        (true, None, None) => "Trabalhando…".to_string(),
        (false, Some(s), _) if tools == 0 => format!("Pensou por {}", fmt_secs(s)),
        (false, None, _) if tools == 0 => "Pensou".to_string(),
        (false, Some(s), _) => format!(
            "Trabalhou por {}, {}",
            fmt_secs(s),
            plural(tools, "passo", "passos")
        ),
        (false, None, _) => plural(tools, "passo", "passos"),
    }
}
/// e as linhas de status. Os passos do agente (ferramentas, raciocínio) ficam de fora.
pub(in crate::app) fn conversation_markdown(s: &store::Session) -> String {
    let mut out = format!("# {}\n", s.title.trim());
    for m in &s.messages {
        match m {
            Msg::User { text, .. } => out.push_str(&format!("\n## Você\n\n{}\n", text.trim())),
            Msg::Assistant { text } => out.push_str(&format!("\n## Agente\n\n{}\n", text.trim())),
            Msg::Status { text, .. } => out.push_str(&format!("\n_{}_\n", text.trim())),
            Msg::Tool { .. } | Msg::Thinking { .. } => {}
        }
    }
    out
}

/// Onde `q` aparece em `text`, sem diferenciar maiúsculas (posições em bytes de `text`).
/// Nome curto para a sidebar: primeiro e último nome ("Ana Maria Souza Lima" → "Ana Lima").
pub(in crate::app) fn short_name(full: &str) -> String {
    let words: Vec<&str> = full.split_whitespace().collect();
    match words.as_slice() {
        [] => String::new(),
        [first, .., last] if words.len() > 2 => format!("{first} {last}"),
        _ => words.join(" "),
    }
}
