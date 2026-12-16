use crate::app::*;
/// Realce de `/comando` no início e `@arquivo` no texto do campo de mensagem.
pub(in crate::app) fn composer_layout_job(
    text: &str,
    wrap_width: f32,
    font: &FontId,
    p: &Palette,
) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let line_h = Some(font.size * theme::PROSE_LINE);
    let base = TextFormat {
        font_id: font.clone(),
        color: p.ink,
        line_height: line_h,
        ..Default::default()
    };
    let token = TextFormat {
        font_id: font.clone(),
        color: p.ink,
        line_height: line_h,
        background: p.hover.gamma_multiply(1.8),
        underline: Stroke::new(1.0, p.border_strong),
        ..Default::default()
    };
    let mut at = 0usize;
    let bytes = text.as_bytes();
    // Comando "/" no começo do texto (após espaços).
    let lead = text.len() - text.trim_start().len();
    if bytes.get(lead) == Some(&b'/') {
        if lead > 0 {
            job.append(&text[..lead], 0.0, base.clone());
        }
        let end = text[lead..]
            .find(char::is_whitespace)
            .map_or(text.len(), |i| lead + i);
        job.append(&text[lead..end], 0.0, token.clone());
        at = end;
    }
    while at < text.len() {
        let rest = &text[at..];
        let Some(rel) = rest.find('@') else {
            job.append(rest, 0.0, base.clone());
            break;
        };
        let pos = at + rel;
        let boundary = pos == 0 || text[..pos].ends_with(char::is_whitespace);
        let tail = &text[pos + 1..];
        let len = tail.find(char::is_whitespace).unwrap_or(tail.len());
        if boundary && len > 0 {
            if pos > at {
                job.append(&text[at..pos], 0.0, base.clone());
            }
            let end = pos + 1 + len;
            job.append(&text[pos..end], 0.0, token.clone());
            at = end;
        } else {
            job.append(&text[at..pos + 1], 0.0, base.clone());
            at = pos + 1;
        }
    }
    if text.is_empty() {
        job.append("", 0.0, base);
    }
    job
}

/// Argumentos de ferramenta em JSON formatados como pares `chave: valor` legíveis; cai em
/// `code_block` se não for um objeto JSON simples.
pub(in crate::app) fn tool_input_view(ui: &mut Ui, input: &str, p: &Palette) {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(input)
    else {
        code_block(ui, input, p);
        return;
    };
    let rows: Vec<(&str, String)> = map
        .iter()
        .filter_map(|(k, v)| {
            let val = match v {
                serde_json::Value::Null => return None,
                serde_json::Value::String(s) if s.trim().is_empty() => return None,
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => b.to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
            Some((k.as_str(), val))
        })
        .collect();
    if rows.is_empty() {
        code_block(ui, input, p);
        return;
    }
    code_card(ui, p, Margin::symmetric(10, 7), |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let mono = FontId::monospace(theme::MONO_SMALL);
        for (k, v) in rows {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(k).font(mono.clone()).color(p.text3));
                wrap_label(ui, &v, mono.clone(), p.ink, true);
            });
        }
    });
}

/// Extensão em minúsculas extraída do caminho/nome de arquivo.
pub(in crate::app) fn lower_ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Metadados unificados por extensão: `(lang, ícone, tom na paleta, entra em file_ref)`.
pub(in crate::app) fn ext_meta(ext: &str) -> (&'static str, &'static str, Option<usize>, bool) {
    match ext {
        "rs" => ("rs", "📄", Some(1), true),
        "swift" => ("swift", "📄", Some(0), true),
        "kt" => ("kt", "📄", Some(0), true),
        "java" => ("java", "📄", Some(0), true),
        "go" => ("go", "📄", Some(0), true),
        "c" => ("c", "📄", Some(0), true),
        "h" => ("c", "📄", Some(0), true),
        "cpp" | "hpp" => ("cpp", "📄", Some(0), true),
        "rb" => ("rb", "📄", Some(0), true),
        "cc" | "cxx" => ("cpp", "📄", Some(0), false),
        "cs" => ("", "📄", Some(0), false),
        "js" | "mjs" => ("js", "📄", Some(4), true),
        "cjs" => ("js", "📄", Some(4), false),
        "jsx" => ("jsx", "📄", Some(4), true),
        "ts" => ("ts", "📄", Some(4), true),
        "tsx" => ("tsx", "📄", Some(4), true),
        "mts" | "cts" => ("ts", "📄", Some(4), false),
        "py" => ("py", "📄", Some(3), true),
        "sh" => ("sh", ">_", Some(3), true),
        "bash" | "zsh" => ("sh", ">_", Some(3), false),
        "fish" | "ps1" => ("", ">_", Some(3), false),
        "json" => ("json", "⚙", Some(2), true),
        "jsonc" => ("json", "📄", Some(2), false),
        "toml" => ("toml", "⚙", Some(2), true),
        "yaml" | "yml" => ("yaml", "⚙", Some(2), true),
        "lock" => ("", "⚙", Some(2), true),
        "ini" | "env" => ("", "⚙", Some(2), false),
        "sql" => ("sql", "📄", None, true),
        "php" => ("", "📄", None, true),
        "md" | "txt" => ("", "📄", Some(5), true),
        "mdx" | "rst" => ("", "📄", Some(5), false),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "icns" | "pdf" => {
            ("", "📄", Some(6), false)
        }
        "html" | "css" | "scss" => ("", "🌐", Some(7), true),
        "htm" | "svg" => ("", "🌐", Some(7), false),
        "vue" => ("", "📄", Some(7), true),
        "svelte" => ("", "📄", Some(7), false),
        _ => ("", "📄", None, false),
    }
}

/// Extensão de arquivo para o realce de sintaxe de `code_tokens`.
pub(in crate::app) fn path_lang(path: &Path) -> &'static str {
    ext_meta(&lower_ext(path)).0
}

/// `/compact [instruções]`: o Slim resume a conversa para liberar contexto (como no terminal).
pub(in crate::app) const COMPACT_COMMAND: &str = "/compact";

/// Comandos do campo de mensagem que o app entende: (comando, o que faz).
pub(in crate::app) const SLASH_COMMANDS: &[(&str, &str)] = &[
    (
        SUBAGENTS_COMMAND,
        "Paraleliza a tarefa usando até 6 subagentes avulsos nesta conversa",
    ),
    (
        SWARM_COMMAND,
        "Monta uma equipe de agentes Slim para a tarefa; esta sessão vira o coordenador",
    ),
    (
        COMPACT_COMMAND,
        "Resume a conversa para liberar contexto; o que vier depois orienta o resumo",
    ),
    (
        PROMPT_AUDIT_COMMAND,
        "Audita AGENTS.md, CLAUDE.md, skills e Memória do projeto (use 'deep' para revisão com o modelo)",
    ),
    (
        "/mode",
        "Troca o modo do projeto: auto, read-only, plan ou code (o mesmo do ⇧ Tab)",
    ),
    (
        "/mcp",
        "Gerencia servidores MCP desta sessão (status, login ou confiança)",
    ),
    (
        "/jobs",
        "Lista comandos em segundo plano e jobs concluídos da conversa",
    ),
    ("/retry", "Retoma uma conexão pausada na sessão ativa"),
    (
        "!cmd",
        "Roda um comando rápido no shell da pasta do projeto",
    ),
    (
        "!& cmd",
        "Roda um comando em segundo plano no shell da pasta do projeto",
    ),
];

/// Pontuação fuzzy/substring (case-insensitive, `query_lower` já em minúsculas) para menus e paleta.
pub(in crate::app) fn fuzzy_score(haystack: &str, query_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let hay = haystack.to_lowercase();
    if hay.starts_with(query_lower) {
        return Some(1000 - (hay.len() as i32).min(200));
    }
    if let Some(pos) = hay.find(query_lower) {
        return Some(600 - (pos as i32).min(200));
    }
    let mut qi = query_lower.chars().peekable();
    let mut score = 100i32;
    let mut last_hit: Option<usize> = None;
    let mut prev_sep = true;
    for (idx, ch) in hay.chars().enumerate() {
        let is_sep = matches!(ch, '/' | '-' | '_' | ' ' | ':' | '.');
        if qi.peek().copied() == Some(ch) {
            qi.next();
            if last_hit == Some(idx.wrapping_sub(1)) {
                score += 18;
            } else if prev_sep {
                score += 12;
            } else {
                score -= 1;
            }
            last_hit = Some(idx);
            if qi.peek().is_none() {
                return Some(score);
            }
        }
        prev_sep = is_sep;
    }
    None
}

/// As instruções de um `/compact` (vazias: o resumo padrão). None quando o texto não é esse comando.
pub(in crate::app) fn compact_args(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(COMPACT_COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// `!& comando` (true: em segundo plano) ou `!comando`, como no terminal; `!!…` continua texto
/// para o agente. O comando vem sem os espaços das pontas (vazio: falta o comando).
pub(in crate::app) fn bang_command(text: &str) -> Option<(bool, &str)> {
    let body = text.strip_prefix('!')?;
    if let Some(background) = body.strip_prefix('&') {
        return Some((true, background.trim()));
    }
    (!body.starts_with('!')).then(|| (false, body.trim()))
}

/// Níveis de esforço que o próprio Slim conhece para um modelo fora do catálogo carregado (os
/// mesmos que ele confere ao abrir e ao trocar de modelo). `None`: o Slim não restringe (o
/// modelo foi digitado; a escolha é da pessoa). Vazio: o modelo não tem esse ajuste.
pub(in crate::app) fn known_effort_levels(
    kind: slim_core::provider::ProviderKind,
    id: &str,
) -> Option<&'static [&'static str]> {
    use slim_core::provider::{
        ProviderKind as K, claude_reasoning_levels, gateway_reasoning_levels, open_code_model,
        zen_model,
    };
    match kind {
        K::Anthropic => Some(claude_reasoning_levels(id)),
        K::OpenCodeGo => open_code_model(id).map(|m| m.reasoning_levels),
        K::OpenCodeZen => zen_model(id).map(|m| m.reasoning_levels),
        // Nos gateways, lista vazia é "aceita qualquer um".
        K::ClinePass | K::CommandCode | K::OpenDesign | K::Xai => {
            Some(gateway_reasoning_levels(kind, id)).filter(|l| !l.is_empty())
        }
        _ => None,
    }
}

/// O esforço que fica ao trocar de modelo: o mesmo, se o novo modelo o aceita e ele não está
/// acima do padrão do modelo; senão vazio (o padrão). Evita herdar "Alto" de um GPT para um
/// Opus 5.5, cujo padrão é Médio.
pub(in crate::app) fn effort_for_new_model(
    effort: &str,
    levels: &[&str],
    default: Option<&str>,
) -> String {
    let effort = effort.trim();
    if effort.is_empty() {
        return String::new();
    }
    let Some(index) = levels.iter().position(|level| *level == effort) else {
        return String::new();
    };
    if let Some(default) =
        default.and_then(|default| levels.iter().position(|level| *level == default))
        && index > default
    {
        return String::new();
    }
    effort.to_string()
}

/// O aviso de que o esforço voltou ao padrão ao trocar de modelo.
pub(in crate::app) fn effort_reset_note(default: Option<&str>) -> String {
    match default {
        Some(default) => format!(
            "Esforço voltou ao padrão do modelo ({}).",
            AgentKind::effort_label(default)
        ),
        None => "Esforço voltou ao padrão do modelo.".to_string(),
    }
}

/// Janela de contexto conhecida (em tokens) para o provedor/modelo escolhido, usada para atualizar
/// o medidor de contexto imediatamente ao trocar de modelo.
pub(in crate::app) fn model_context_window(
    provider: Option<slim_tui::api::LoginProvider>,
    model: &str,
) -> Option<u64> {
    use slim_core::provider as sp;
    use slim_tui::api::LoginProvider as P;
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    match provider? {
        P::Anthropic => sp::command_code_model(model)
            .map(|m| m.context_window)
            .or_else(|| sp::claude_context_window(model)),
        P::OpenAiCodex => sp::codex_model(model).map(|m| m.context_window),
        P::OpenCodeGo => sp::resolve_open_code_model(model).and_then(|m| m.context_window),
        P::OpenCodeZen => sp::zen_model(model).and_then(|m| m.context_window),
        P::ClinePass => sp::clinepass_model(model).map(|m| m.context_window),
        P::CommandCode => sp::command_code_model(model).map(|m| m.context_window),
        P::Xai => sp::xai_model(model).map(|m| m.context_window),
        P::OpenDesign => sp::open_design_model(model).map(|m| m.context_window),
        P::Devin => sp::devin_model(model).map(|m| m.context_window),
        P::AntigravityCli => sp::antigravity_model(model).map(|m| m.context_window),
        P::QoderCli => sp::qoder_model(model).map(|m| m.context_window),
    }
}

/// Bolhas inseridas localmente via `push_command` (`/compact`, `!cmd`, `/mcp`, `/jobs`, `/mode`,
/// `/prompt-audit` local): aparecem na conversa mas NÃO criam turno em `slim_core::session::list_turns()`.
pub(in crate::app) fn is_non_turn_command_bubble(text: &str) -> bool {
    compact_args(text).is_some()
        || bang_command(text).is_some()
        || native_slash(text).is_some()
        || matches!(
            crate::app::prompt_audit::parse_prompt_audit(text),
            Some(crate::app::prompt_audit::PromptAuditMode::Local)
        )
}

/// Verdadeiro apenas para mensagens de usuário que correspondem a um turno real do Slim.
pub(in crate::app) fn is_turn_user_msg(msg: &crate::store::Msg) -> bool {
    matches!(msg, crate::store::Msg::User { text, .. } if !is_non_turn_command_bubble(text))
}

/// Um texto que é comando (`/…` do app, do Slim ou uma skill; `!…` do shell): na fila ele é um
/// item próprio, porque o comando leva o texto inteiro (um "!ls" junto de uma mensagem rodaria a
/// mensagem no shell).
pub(in crate::app) fn is_command(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('/') || bang_command(t).is_some()
}

/// Mais um texto no fim da fila: junta com o último se os dois forem texto comum.
pub(in crate::app) fn queue_push(q: &mut Vec<String>, text: String) {
    match q.last_mut() {
        Some(last) if !is_command(last) && !is_command(&text) => {
            last.push_str("\n\n");
            last.push_str(&text);
        }
        _ => q.push(text),
    }
}

/// Comandos em segundo plano que terminaram mostrados na linha dos comandos, acima do campo (o
/// `/jobs` lista todos os que o motor guarda).
pub(in crate::app) const JOBS_DONE_SHOWN: usize = 3;

/// O `/jobs`: os comandos em segundo plano que rodam e os que terminaram (do mais recente).
pub(in crate::app) fn jobs_list(
    running: &[crate::slim::JobView],
    done: &[crate::slim::JobView],
) -> String {
    if running.is_empty() && done.is_empty() {
        return "Nenhum comando em segundo plano nesta conversa.".to_string();
    }
    let line = |j: &crate::slim::JobView| {
        let mut l = format!(
            "• {} · {} · {}",
            j.id,
            j.command.lines().next().unwrap_or(""),
            fmt_secs(j.elapsed_s)
        );
        if let Some(outcome) = &j.outcome {
            l.push_str(&format!(" · {outcome}"));
        }
        l
    };
    let mut out = Vec::new();
    if running.is_empty() {
        out.push("Nenhum comando em segundo plano rodando nesta conversa.".to_string());
    } else {
        out.extend(running.iter().map(line));
    }
    if !done.is_empty() {
        out.push("Terminados:".to_string());
        out.extend(done.iter().map(line));
    }
    let hint = if running.is_empty() {
        "A saída dos últimos que terminaram fica na linha dos comandos, acima do campo."
    } else {
        "Ver a saída, interromper e parar ficam na linha dos comandos, acima do campo (com a saída dos últimos que terminaram)."
    };
    out.push(hint.to_string());
    out.join("\n")
}

/// Aviso de quem manda, com o agente trabalhando, uma mensagem com imagem ou `@arquivo`.
pub(in crate::app) const ATTACHMENT_WAITS: &str = "Mensagem com anexo vai quando o agente terminar: o Slim só anexa arquivos e imagens no começo de uma resposta.";

/// "N comandos em segundo plano param." (fechar o app, excluir a conversa ou o projeto).
pub(in crate::app) fn jobs_stop_text(n: usize) -> String {
    if n == 1 {
        "O comando em segundo plano que está rodando vai parar.".to_string()
    } else {
        format!("Os {n} comandos em segundo plano que estão rodando vão parar.")
    }
}

/// O modo de `/mode NOME`, com os nomes do terminal ("auto" é o Acesso total).
pub(in crate::app) fn mode_arg(name: &str) -> Option<Autonomy> {
    match name.to_ascii_lowercase().as_str() {
        "auto" => Some(Autonomy::Full),
        "read-only" | "readonly" => Some(Autonomy::ReadOnly),
        "plan" => Some(Autonomy::Plan),
        "code" => Some(Autonomy::Code),
        _ => None,
    }
}

/// O nome de um comando do próprio Slim no começo do texto ("/mcp trust" → "mcp"). `/compact`
/// tem caminho próprio; skills e o `/swarm` do desktop não são comandos do Slim.
pub(in crate::app) fn native_slash(text: &str) -> Option<&str> {
    let name = text.split_whitespace().next()?.strip_prefix('/')?;
    (name != "compact" && slim_tui::reducer::is_native_slash_command(name)).then_some(name)
}

/// Arquivos que o "@" lista de cada vez, quantos o índice guarda e por quanto tempo ele vale.
pub(in crate::app) const MENTION_ROWS: usize = 8;
pub(in crate::app) const FILES_INDEX_MAX: usize = 20_000;
pub(in crate::app) const FILES_INDEX_TTL: Duration = Duration::from_secs(30);

/// O que o menu do campo mostra.
pub(in crate::app) enum ComposerMenu {
    /// (comando, o que faz): os do app e as skills do projeto.
    Slash(Vec<(String, String)>),
    /// `range` é o "@busca" no texto (em bytes); `loading` enquanto os arquivos não chegam.
    Mention {
        range: std::ops::Range<usize>,
        query: String,
        hits: Vec<String>,
        loading: bool,
    },
}

impl ComposerMenu {
    pub(in crate::app) fn rows(&self) -> usize {
        match self {
            ComposerMenu::Slash(c) => c.len(),
            ComposerMenu::Mention { hits, .. } => hits.len(),
        }
    }

    /// Muda quando a lista muda: o destaque volta para a primeira linha.
    pub(in crate::app) fn key(&self) -> String {
        match self {
            ComposerMenu::Slash(c) => format!("/{}", c.len()),
            ComposerMenu::Mention { query, hits, .. } => format!("@{query}\0{}", hits.len()),
        }
    }
}

pub(in crate::app) enum MenuPick {
    Command(String),
    File(String),
}

/// Título e detalhe de um erro na conversa. Erros crus do provedor/executor ou bloqueios de
/// filtro ganham título limpo em português e o texto técnico vira o detalhe; os outros usam a
/// primeira linha como título (separando linhas únicas longas com `: `) e o resto como detalhe.
pub(in crate::app) fn error_parts(text: &str) -> (String, String) {
    const PROVIDER: &str = "provider error:";
    const EXECUTOR: &str = "agent executor error:";
    let text = text
        .trim()
        .trim_start_matches(['⚠', '\u{fe0f}'])
        .trim_start();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim();
    let rest = rest.trim();
    if first
        .get(..PROVIDER.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(PROVIDER))
    {
        let detail: Vec<&str> = [first[PROVIDER.len()..].trim(), rest]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        return ("O provedor devolveu um erro".into(), detail.join("\n"));
    }
    let low = text.to_lowercase();
    if [
        "content safety",
        "safety filter",
        "blocked by gemini",
        "policy violation",
        "content_policy",
    ]
    .iter()
    .any(|kw| low.contains(kw))
    {
        return (
            "Resposta bloqueada pelo filtro do provedor".into(),
            text.to_string(),
        );
    }
    if first
        .get(..EXECUTOR.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(EXECUTOR))
    {
        let detail: Vec<&str> = [first[EXECUTOR.len()..].trim(), rest]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        return (
            "O provedor interrompeu a execução".into(),
            detail.join("\n"),
        );
    }
    if rest.is_empty() && first.chars().count() > 110 {
        if let Some((head, tail)) = first.split_once(": ") {
            let head = head.trim();
            let tail = tail.trim();
            if !head.is_empty() && !tail.is_empty() && head.chars().count() <= 80 {
                return (head.to_string(), tail.to_string());
            }
        }
        if ["error:", "failed", "exception", "status ", "http "]
            .iter()
            .any(|kw| low.contains(kw))
        {
            return ("O provedor devolveu um erro".into(), first.to_string());
        }
    }
    (first.to_string(), rest.to_string())
}

/// Põe o foco no campo de mensagem com o cursor na posição `caret` (em caracteres).
pub(in crate::app) fn focus_composer_at(ctx: &egui::Context, caret: usize) {
    let mut st = egui::text_edit::TextEditState::load(ctx, composer_id()).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
        egui::text::CCursor::new(caret),
    )));
    st.store(ctx, composer_id());
    ctx.memory_mut(|m| m.request_focus(composer_id()));
}

/// Põe o foco no campo de mensagem com o cursor no fim de `text` (o que acabou de ir para ele).
pub(in crate::app) fn focus_composer_at_end(ctx: &egui::Context, text: &str) {
    focus_composer_at(ctx, text.chars().count());
}

/// Coluna do ícone dos avisos da conversa e o vão até o título: o corpo começa onde o título começa.
pub(in crate::app) const NOTICE_ICON: f32 = 18.0;
pub(in crate::app) const NOTICE_GAP: f32 = 8.0;

/// Estado do auto-scroll cooperativo: desengata imediatamente em qualquer rolagem para cima (roda,
/// trackpad, arrasto da barra ou PageUp) e só reengata quando o usuário volta ao fundo ou pede.
pub(in crate::app) fn update_chat_pin(
    pinned: bool,
    prev: Option<(f32, f32)>,
    cur_off: f32,
    cur_h: f32,
    hidden: f32,
    wheel_y: f32,
    jump: bool,
) -> bool {
    if jump {
        return true;
    }
    if wheel_y > 0.0 {
        return false;
    }
    if let Some((prev_off, prev_h)) = prev {
        // O offset recuou sem o conteúdo ter encolhido: o usuário arrastou a barra ou usou PageUp.
        if cur_off + 1.0 < prev_off && cur_h + 1.0 >= prev_h {
            return false;
        }
        // Rolou para baixo até encostar no fim: reengata.
        if hidden <= 8.0 && (wheel_y < 0.0 || cur_off > prev_off + 1.0) {
            return true;
        }
    }
    if !pinned && hidden <= 2.0 && prev.is_none_or(|(_, prev_h)| cur_h <= prev_h + 1.0) {
        return true;
    }
    pinned
}

/// O comando sendo digitado: o texto começa com "/" e ainda não tem espaço.
pub(in crate::app) fn slash_query(text: &str) -> Option<&str> {
    let q = text.strip_prefix('/')?;
    (!q.contains(char::is_whitespace)).then_some(q)
}

/// A palavra que termina no cursor (em letras), quando ela começa com "@": o começo dela em bytes
/// e o que vem depois do "@". O cursor tem que estar no fim da palavra, e um "@" no meio dela
/// (um e-mail) não conta.
pub(in crate::app) fn mention_at(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(b, _)| b);
    if text[end..]
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    let before = &text[..end];
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(b, c)| b + c.len_utf8());
    let q = before[start..].strip_prefix('@')?;
    (!q.contains('@')).then_some((start, q))
}

/// Consome um pressionamento de tecla apenas quando os modificadores batem exatamente
/// Pasta das imagens coladas no campo (fora do projeto, para não sujar o repositório).
pub(in crate::app) fn pasted_dir() -> PathBuf {
    std::env::temp_dir().join("slim-desktop-anexos")
}

/// Grava a imagem colada como PNG e devolve o caminho.
pub(in crate::app) fn save_pasted_image(img: &egui::ColorImage) -> Result<PathBuf, String> {
    if img.size[0] == 0 || img.size[1] == 0 {
        return Err("a imagem está vazia".into());
    }
    let path = pasted_dir().join(format!("imagem-colada-{}.png", store::now_ms()));
    crate::save_png(&path, img)?;
    Ok(path)
}

/// Lado maior da miniatura dos anexos de imagem, em pixels da imagem.
pub(in crate::app) const THUMB_PX: usize = 96;
/// Imagens maiores que isto não ganham miniatura (ler tudo travaria a tela).
pub(in crate::app) const THUMB_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Lê um PNG, reduzindo opcionalmente ao maior lado `max_side` (amostra simples, sem suavizar).
pub(in crate::app) fn decode_png(path: &Path, max_side: Option<usize>) -> Option<egui::ColorImage> {
    if std::fs::metadata(path).ok()?.len() > THUMB_MAX_BYTES {
        return None;
    }
    let reader = image::ImageReader::with_format(
        std::io::BufReader::new(std::fs::File::open(path).ok()?),
        image::ImageFormat::Png,
    );
    let img = reader.decode().ok()?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let rgba = img.into_rgba8();
    let raw = rgba.as_raw();
    let step = max_side.map_or(1, |m| w.max(h).div_ceil(m).max(1));
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let mut pixels = Vec::with_capacity(tw * th);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * 4;
            pixels.push(Color32::from_rgba_unmultiplied(
                raw[i],
                raw[i + 1],
                raw[i + 2],
                raw[i + 3],
            ));
        }
    }
    Some(egui::ColorImage {
        size: [tw, th],
        source_size: Vec2::new(tw as f32, th as f32),
        pixels,
    })
}

pub(in crate::app) fn png_thumbnail(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(THUMB_PX))
}

pub(in crate::app) fn png_full(path: &Path) -> Option<egui::ColorImage> {
    decode_png(path, Some(1600))
}

/// Resolve um caminho de anexo relativo contra `ws_dir` (com fallback para `proj_path`).
pub(in crate::app) fn resolve_attachment_path(
    raw: &str,
    ws_dir: Option<&Path>,
    proj_path: Option<&Path>,
) -> String {
    let p = Path::new(raw);
    if p.is_absolute() {
        return raw.to_string();
    }
    if let Some(ws) = ws_dir {
        let candidate = ws.join(p);
        if candidate.exists() || proj_path.is_none() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    if let Some(proj) = proj_path {
        let candidate = proj.join(p);
        if candidate.exists() || ws_dir.is_none() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    ws_dir
        .map(|ws| ws.join(p).to_string_lossy().into_owned())
        .unwrap_or_else(|| raw.to_string())
}

/// Miniatura de um anexo PNG, lida uma vez e guardada.
pub(in crate::app) fn attachment_thumb(
    ui: &Ui,
    path: &str,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
) -> Option<egui::TextureHandle> {
    if !path.to_lowercase().ends_with(".png") {
        return None;
    }
    thumbs
        .entry(path.to_string())
        .or_insert_with(|| {
            png_thumbnail(Path::new(path)).map(|img| {
                ui.ctx()
                    .load_texture(format!("anexo:{path}"), img, egui::TextureOptions::LINEAR)
            })
        })
        .clone()
}

pub(in crate::app) fn attachment_pill(
    ui: &mut Ui,
    p: &Palette,
    path: &str,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
) -> egui::Response {
    const H: f32 = 28.0;
    const X: f32 = 18.0;
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let galley = measure_text(
        ui.painter(),
        &elide_chars(&name, 32),
        FontId::proportional(theme::FS_SMALL),
    );
    let w = 8.0 + 14.0 + 6.0 + galley.size().x + 4.0 + X + 5.0;
    let (r, body) = ui.allocate_exact_size(Vec2::new(w, H), Sense::hover());
    rect_box(
        ui.painter(),
        r,
        theme::ROW_RADIUS,
        p.hover.gamma_multiply(1.4),
        Stroke::new(1.0, p.border),
    );
    // Imagem: a miniatura no lugar do ícone de arquivo.
    let icon = egui::Rect::from_center_size(
        egui::pos2(r.left() + 8.0 + 7.0, r.center().y),
        Vec2::splat(18.0),
    );
    let hover_thumb = match attachment_thumb(ui, path, thumbs) {
        Some(tex) => {
            let fit = tex.size_vec2() * (icon.width() / tex.size_vec2().max_elem());
            let at = egui::Rect::from_center_size(icon.center(), fit);
            egui::Image::new((tex.id(), fit))
                .corner_radius(CornerRadius::same(theme::RADIUS_XS))
                .paint_at(ui, at);
            Some(tex)
        }
        None => {
            paint_icon(ui.painter(), icon.center(), "📄", 13.5, p.text2);
            None
        }
    };
    galley_mid_y(
        ui.painter(),
        r.left() + 8.0 + 14.0 + 6.0,
        r.center().y,
        galley,
        p.ink,
    );
    let xr = egui::Rect::from_center_size(
        egui::pos2(r.right() - 5.0 - X / 2.0, r.center().y),
        Vec2::splat(X),
    );
    let x = ui.interact(xr, body.id.with("tirar"), Sense::click());
    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Tirar {name}")));
    let h = hover_anim(ui, &x);
    rect_fill(
        ui.painter(),
        xr,
        theme::RADIUS_S,
        p.hover.gamma_multiply(1.6 * h),
    );
    paint_icon(
        ui.painter(),
        xr.center(),
        "✕",
        12.0,
        p.text3.lerp_to_gamma(p.ink, h),
    );
    focus_ring(ui, &x, xr, theme::RADIUS_S, p);
    if let Some(tex) = hover_thumb {
        body.on_hover_ui(|ui| {
            ui.set_max_width(236.0);
            let sz = tex.size_vec2();
            let scale = (220.0 / sz.x.max(1.0)).min(160.0 / sz.y.max(1.0)).min(1.0);
            let show = sz * scale;
            ui.add(
                egui::Image::new((tex.id(), show))
                    .corner_radius(CornerRadius::same(theme::RADIUS_S)),
            );
            ui.add_space(4.0);
            ui.label(RichText::new(path).size(theme::FS_CAPTION).color(p.text2));
        });
    } else {
        body.on_hover_text(path);
    }
    x.on_hover_text("Tirar o anexo")
}

pub(in crate::app) enum SaveTask {
    #[cfg(test)]
    Bytes(Vec<u8>),
    Store(Box<Store>),
}

/// Grava o estado em outra thread. Se chegarem vários salvamentos enquanto um grava, só o
/// mais novo é escrito.
pub(in crate::app) struct Saver {
    pub(in crate::app) tx: Option<std::sync::mpsc::Sender<SaveTask>>,
    pub(in crate::app) errors: std::sync::mpsc::Receiver<String>,
    pub(in crate::app) thread: Option<std::thread::JoinHandle<()>>,
}

impl Saver {
    pub(in crate::app) fn start(path: PathBuf, mut saved_revs: HashMap<u64, u64>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<SaveTask>();
        let (err_tx, errors) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("slim-desktop-salvar".into())
            .spawn(move || {
                // Reaproveita o buffer, o mapa de revisões e o hash do cabeçalho já gravados em disco.
                let mut buf = Vec::with_capacity(4096);
                let mut last_header_hash = None;
                while let Ok(mut task) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        task = newer;
                    }
                    let res = match task {
                        #[cfg(test)]
                        SaveTask::Bytes(bytes) => store::write_atomic(&path, &bytes),
                        SaveTask::Store(snapshot) => {
                            let prep = store::prepare_sharded_save(
                                &path,
                                &snapshot,
                                &saved_revs,
                                last_header_hash,
                                &mut buf,
                            );
                            // Solta o retrato antes de qualquer `fsync` para reduzir contenção CoW em `Arc<Session>`.
                            drop(snapshot);
                            match prep {
                                Ok(Some(p)) => store::commit_prepared_sharded_save(
                                    &path,
                                    p,
                                    &mut saved_revs,
                                    &mut last_header_hash,
                                ),
                                Ok(None) => Ok(()),
                                Err(e) => Err(e),
                            }
                        }
                    };
                    if let Err(e) = res {
                        let _ = err_tx.send(e.to_string());
                        crate::agent::wake();
                    }
                }
            })
            .ok();
        Saver {
            tx: Some(tx),
            errors,
            thread,
        }
    }

    /// Entrega bytes já serializados para gravar (usado nos testes); devolve-os se não há quem grave.
    #[cfg(test)]
    pub(in crate::app) fn write(&self, bytes: Vec<u8>) -> Result<(), Vec<u8>> {
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Bytes(bytes)).map_err(|e| match e.0 {
                SaveTask::Bytes(b) => b,
                SaveTask::Store(_) => unreachable!(),
            }),
            _ => Err(bytes),
        }
    }

    /// Entrega o estado para serializar e gravar em segundo plano; devolve-o se não há quem grave.
    pub(in crate::app) fn write_store(&self, snapshot: Store) -> Result<(), Box<Store>> {
        let boxed = Box::new(snapshot);
        match (&self.tx, &self.thread) {
            (Some(tx), Some(_)) => tx.send(SaveTask::Store(boxed)).map_err(|e| match e.0 {
                SaveTask::Store(s) => s,
                #[cfg(test)]
                SaveTask::Bytes(_) => unreachable!(),
            }),
            _ => Err(boxed),
        }
    }

    pub(in crate::app) fn failed(&self) -> Option<String> {
        self.errors.try_iter().last()
    }

    /// Termina o que estiver na fila e devolve o último erro, se houve.
    pub(in crate::app) fn finish(mut self) -> Option<Result<(), String>> {
        drop(self.tx.take());
        let thread = self.thread.take()?;
        let _ = thread.join();
        Some(self.errors.try_iter().last().map_or(Ok(()), Err))
    }
}

/// `None` se ela cabe inteira: só recolhe quando sobra bastante para esconder.
pub(in crate::app) fn user_preview(text: &str) -> Option<&str> {
    const LINES: usize = 10;
    const CHARS: usize = 700;
    if text.lines().count() <= LINES + 4 && text.chars().count() <= CHARS + 300 {
        return None;
    }
    let mut end = text
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(text.len(), |(b, _)| b);
    if let Some((b, _)) = text.char_indices().nth(CHARS)
        && b < end
    {
        // Sem partir uma palavra, se houver um espaço perto.
        end = text[..b]
            .rfind(char::is_whitespace)
            .filter(|&w| b - w < 60)
            .unwrap_or(b);
    }
    Some(text[..end].trim_end())
}

/// O que foi junto com a mensagem (o aviso "Foi junto com a mensagem:"), item por item: o nome
/// curto, a linha inteira (para a dica) e se é a saída de um comando.
pub(in crate::app) fn attachment_items(text: &str) -> Option<Vec<(String, String, bool)>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "Foi junto com a mensagem:" {
        return None;
    }
    let items: Vec<(String, String, bool)> = lines
        .filter_map(|l| l.trim().strip_prefix("• "))
        .map(|item| match item.strip_prefix("a saída de ") {
            Some(cmd) => (elide_chars(cmd, 40), item.to_string(), true),
            None => {
                let path = item.split(" (").next().unwrap_or(item);
                (
                    path.rsplit('/').next().unwrap_or(path).to_string(),
                    item.to_string(),
                    false,
                )
            }
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Etiqueta de um anexo: ícone e nome, numa borda leve.
pub(in crate::app) fn attachment_chip(
    ui: &mut Ui,
    p: &Palette,
    glyph: &str,
    name: &str,
) -> egui::Response {
    let g = measure_text(ui.painter(), name, FontId::proportional(theme::FS_SMALL));
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 32.0, 24.0), Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Anexo: {name}"))
    });
    rect_box(
        ui.painter(),
        r,
        theme::RADIUS_S,
        Color32::TRANSPARENT,
        Stroke::new(1.0, p.border),
    );
    paint_icon(
        ui.painter(),
        egui::pos2(r.left() + 14.0, r.center().y),
        glyph,
        12.0,
        p.text3,
    );
    galley_mid_y(ui.painter(), r.left() + 24.0, r.center().y, g, p.text2);
    resp
}

pub(in crate::app) fn ime_preedit_active(ui: &Ui, edit_id: Id, focused: bool) -> bool {
    let ime_id = edit_id.with("ime-preedit");
    let (mut ime_preedit, mut ime_now) = (temp_flag(ui, ime_id), false);
    ui.input(|i| {
        for e in &i.events {
            if let egui::Event::Ime(ev) = e {
                #[allow(deprecated)]
                match ev {
                    egui::ImeEvent::Preedit { text, .. } => {
                        ime_now = true;
                        ime_preedit = !text.is_empty();
                    }
                    egui::ImeEvent::Commit(_) => {
                        ime_now = true;
                        ime_preedit = false;
                    }
                    egui::ImeEvent::Disabled => ime_preedit = false,
                    _ => {}
                }
            }
        }
    });
    if !focused {
        ime_preedit = false;
    }
    set_temp(ui.ctx(), ime_id, ime_preedit);
    ime_preedit || ime_now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_attachment_path_and_thumb_work_for_relative_path_outside_cwd() {
        let ws_dir = crate::util::TestDir::new("attach-ws");
        let proj_dir = crate::util::TestDir::new("attach-proj");
        let img = egui::ColorImage::filled([8, 8], Color32::from_rgb(12, 180, 90));
        crate::save_png(&proj_dir.path().join("img.png"), &img).unwrap();

        let resolved =
            resolve_attachment_path("img.png", Some(ws_dir.path()), Some(proj_dir.path()));
        let expected = proj_dir
            .path()
            .join("img.png")
            .to_string_lossy()
            .into_owned();
        assert_eq!(resolved, expected);
        assert!(png_thumbnail(Path::new(&resolved)).is_some());

        let ctx = crate::app::tests::headless();
        let mut thumbs = HashMap::new();
        let mut out = ctx.run_ui(crate::app::tests::input(0.0, Vec::new()), |ui| {
            let tex = attachment_thumb(ui, &resolved, &mut thumbs);
            assert!(
                tex.is_some(),
                "relative attachment resolved to proj_dir must decode"
            );
        });
        out.textures_delta.clear();
        assert!(thumbs.get(&resolved).is_some_and(Option::is_some));

        // When also present in ws_dir, ws_dir takes precedence over proj_dir.
        crate::save_png(&ws_dir.path().join("img.png"), &img).unwrap();
        let resolved_ws =
            resolve_attachment_path("img.png", Some(ws_dir.path()), Some(proj_dir.path()));
        assert_eq!(
            resolved_ws,
            ws_dir.path().join("img.png").to_string_lossy().into_owned()
        );
    }
}
