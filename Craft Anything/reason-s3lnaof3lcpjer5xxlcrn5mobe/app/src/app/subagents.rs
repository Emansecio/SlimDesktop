//! Subagentes avulsos em tempo real no Slim Desktop:
//! - Exibição aninhada na sidebar sob a conversa pai (igual ao Antigravity)
//! - Visão focada ao vivo ao clicar num subagente (passos em tempo real, streaming, pausar/retomar,
//!   cancelar e envio de mensagem em modo `steer` imediato ou `queue` na fila)
//! - Faixa compacta acima do composer da conversa pai com controles diretos
//! - Comando `/subagents <tarefa>` para forçar paralelização sob demanda.

use super::*;
use crate::agent::int_br;
use crate::slim::{SubagentInfo, SubagentStatus};

/// Comando de barra para forçar decomposição paralela com subagentes avulsos nesta conversa.
pub(super) const SUBAGENTS_COMMAND: &str = "/subagents";

/// Extrai a tarefa após `/subagents ` (exige espaço ou texto após o comando).
pub(super) fn subagents_task(text: &str) -> Option<&str> {
    let trimmed = text.trim_start();
    let rest = trimmed.strip_prefix(SUBAGENTS_COMMAND)?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(char::is_whitespace).map(str::trim)
}

/// Envolve o prompt do usuário com a diretiva explícita de paralelização quando `/subagents` foi usado.
pub(super) fn compose_subagents_prompt(task: &str) -> String {
    format!(
        "{task}\n\n\
        [Diretiva /subagents]\n\
        Decomponha esta tarefa em frentes independentes e execute-as em paralelo usando a ferramenta `subagent` \
        (até 6 subagentes simultâneos). Dê a cada subagente um papel curto (`role`) e instruções autocontidas; \
        se houver edição paralela, atribua arquivos disjuntos a cada um. Ao final, consolide os resultados para o usuário."
    )
}

/// Estado efêmero de UI dos subagentes por conversa.
#[derive(Default)]
pub(super) struct SubagentUiState {
    /// Subagente aberto em tela cheia na área principal: `(session_id, subagent_id)`.
    pub focus: Option<(u64, String)>,
    /// IDs de subagentes já finalizados dispensados da faixa acima do composer.
    pub dismissed: HashMap<u64, HashSet<String>>,
    /// Mini-campo de intervenção inline aberto na faixa: `(session_id, subagent_id)`.
    pub inline_steer_for: Option<(u64, String)>,
    /// Texto do campo de mensagem (usado tanto na visão focada quanto na intervenção inline).
    pub draft: String,
    /// Conversas cujo painel já abriu sozinho para os subagentes ativos de agora; sai quando
    /// todos terminam, para o próximo lote abrir de novo.
    pub panel_opened: HashSet<u64>,
    /// Markdown do texto ao vivo da visão focada: muda a cada trecho, então fica fora do cache
    /// do chat (que zera inteiro ao encher).
    pub live_md: HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
}

mod panel;
mod rows;
#[cfg(test)]
mod tests;

use rows::*;

pub(super) fn subagent_now_line(sub: &SubagentInfo) -> Option<String> {
    Some(match sub.status {
        s if s.is_terminal() => return None,
        SubagentStatus::Paused => "Pausado".to_string(),
        SubagentStatus::Queued => "Aguardando vaga".to_string(),
        _ => match sub.steps.iter().rev().find(|s| s.running) {
            // O passo em andamento diz mais (e oscila menos) que a última linha de saída dele.
            Some(step) => {
                let kind = ToolKind::from_name(&step.name);
                let verb = kind.running_verb().unwrap_or(&step.name);
                let target = step.target.lines().next().unwrap_or("").trim();
                if target.is_empty() {
                    verb.to_string()
                } else {
                    format!("{verb} {target}")
                }
            }
            None if sub.thinking => {
                let thought = sub.live_thinking.trim();
                if thought.is_empty() {
                    "Pensando…".to_string()
                } else {
                    let (tail, _) = thinking_tail(thought, 72);
                    let snippet = tail.strip_prefix("… ").unwrap_or(&tail).replace('\n', " ");
                    format!("Pensando · {snippet}")
                }
            }
            None if !sub.live_text.trim().is_empty() && sub.result.is_none() => {
                "Escrevendo resposta…".to_string()
            }
            None => match sub.activity.lines().map(str::trim).find(|l| !l.is_empty()) {
                Some(line) => line.to_string(),
                None => "Trabalhando…".to_string(),
            },
        },
    })
}

/// Extrai o ID de subagente (ex.: `sub-1`) do JSON de entrada ou do cabeçalho da saída.
fn extract_subagent_id(input: &str, output: Option<&str>) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input)
        && let Some(id) = v
            .get("id")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(id.to_owned());
    }
    let out = output?;
    // Formatos emitidos por `slim-core`: `[subagent sub-1 · ...]` ou `Subagente sub-1 ...`.
    if let Some(rest) = out.trim_start().strip_prefix("[subagent ")
        && let Some(id) = rest.split_whitespace().next()
    {
        return Some(id.trim_end_matches(']').to_owned());
    }
    if let Some(rest) = out.trim_start().strip_prefix("Subagente ")
        && let Some(id) = rest.split_whitespace().next()
        && id.starts_with("sub-")
    {
        return Some(id.trim_end_matches(['.', ',', ':']).to_owned());
    }
    None
}

/// Associa um passo `subagent` / `subagent_control` do histórico ao seu `SubagentInfo` vivo.
pub(in crate::app) fn match_tool_subagent<'a>(
    input: &str,
    output: Option<&str>,
    live: &'a [SubagentInfo],
) -> Option<&'a SubagentInfo> {
    if live.is_empty() {
        return None;
    }
    if let Some(id) = extract_subagent_id(input, output)
        && let Some(found) = live.iter().find(|s| s.id == id)
    {
        return Some(found);
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input)
        && let Some(role) = v
            .get("role")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && let Some(found) = live
            .iter()
            .rev()
            .find(|s| s.role.trim().eq_ignore_ascii_case(role))
    {
        return Some(found);
    }
    None
}

/// Verbo e alvo limpos em PT-BR para chamadas `subagent` / `subagent_control` na conversa pai.
pub(in crate::app) fn subagent_tool_label(
    name: &str,
    input: &str,
    running: bool,
) -> Option<(&'static str, String)> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    if name.eq_ignore_ascii_case("subagent_control") {
        let action = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
        let id = v
            .get("id")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let verb = match (action, running) {
            ("wait", true) => "Aguardando subagentes",
            ("wait", false) => "Aguardou subagentes",
            ("status", true) => "Verificando subagentes",
            ("status", false) => "Verificou subagentes",
            ("pause", _) => "Pausou subagente",
            ("resume", _) => "Retomou subagente",
            ("message", _) => "Orientou subagente",
            ("cancel", _) => "Cancelou subagente",
            _ => return None,
        };
        return Some((verb, id));
    }
    if name.eq_ignore_ascii_case("subagent")
        || name.eq_ignore_ascii_case("task")
        || name.eq_ignore_ascii_case("agent")
    {
        let role = v
            .get("role")
            .or_else(|| v.get("description"))
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return Some(("Subagente", elide_chars(role, 72)));
    }
    None
}

/// Nota curta exibida à direita da linha colapsada do subagente na conversa principal.
pub(in crate::app) fn subagent_inline_note(sub: &SubagentInfo) -> String {
    let steps = (!sub.steps.is_empty()).then(|| plural(sub.steps.len(), "passo", "passos"));
    if let Some(now) = subagent_now_line(sub) {
        let now_short = elide_chars(&now, 42);
        match steps {
            Some(st) => format!("{now_short} · {st}"),
            None => now_short,
        }
    } else {
        let label = match sub.status {
            SubagentStatus::Completed => "Concluído",
            SubagentStatus::Failed => "Falhou",
            SubagentStatus::Cancelled => "Cancelado",
            _ => "",
        };
        match (label.is_empty(), steps) {
            (false, Some(st)) => format!("{label} · {st}"),
            (false, None) => label.to_owned(),
            (true, Some(st)) => st,
            (true, None) => String::new(),
        }
    }
}

/// Separa o cabeçalho `[subagent sub-1 · ...]` do corpo Markdown retornado ao agente pai.
pub(super) fn split_subagent_output(raw: &str) -> (Option<&str>, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("[subagent ")
        && let Some((head, body)) = rest.split_once('\n')
        && let Some(meta) = head.strip_suffix(']')
    {
        return (Some(meta), body.trim());
    }
    (None, trimmed)
}
