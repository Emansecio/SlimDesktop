//! Subagentes avulsos em tempo real no Slim Desktop:
//! - Aba dedicada no painel direito (`WsTab::Subagents`) com filtros, totais e ações em lote
//! - Visão focada ao vivo ao clicar num subagente (passos em tempo real, streaming incremental,
//!   pausar/retomar, cancelar, copiar, abrir arquivos e follow-up/relançamento após conclusão)
//! - Faixa compacta acima do composer da conversa pai com controles diretos e rolagem limitada
//! - Cards inline na linha do tempo de passos e comando `/subagents <tarefa>`.

use super::*;
use crate::agent::int_br;
use crate::slim::{SubagentInfo, SubagentStatus};
use eframe::egui::{Label, Painter, Pos2, Rect, ScrollArea, Shape, pos2};
use swarm_panel::{f_cap, f_sm, lbl, lbl_t, lbl_w, ltr, row_hover, rtl};

/// Comando de barra para forçar decomposição paralela com subagentes avulsos nesta conversa.
pub(super) const SUBAGENTS_COMMAND: &str = "/subagents";

/// Extrai a tarefa após `/subagents ` (exige espaço ou texto após o comando).
pub(super) fn subagents_task(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(SUBAGENTS_COMMAND)?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(char::is_whitespace).map(str::trim)
}

/// Envolve o prompt do usuário com a diretiva de paralelização condicional quando `/subagents` foi usado.
pub(super) fn compose_subagents_prompt(task: &str) -> String {
    format!(
        "{task}\n\n\
        [Diretiva /subagents]\n\
        Avalie se esta tarefa se beneficia de dividir em frentes independentes em paralelo com a ferramenta `subagent` \
        (até 6 subagentes simultâneos). Delegue quando houver contexto isolável ou arquivos disjuntos; se a tarefa for \
        pequena ou fortemente acoplada, resolva diretamente sem delegação redundante. Para cada subagente criado, dê \
        um papel curto (`role`) e instruções autocontidas, atribua arquivos disjuntos nas edições e confie nos achados \
        retornados em vez de repetir as mesmas leituras. Para subagentes `readonly: true` de busca ou descoberta simples, \
        prefira `model_tier: \"fast\"` (mantendo o modelo atual quando a análise exigir raciocínio profundo). Ao final, \
        consolide os resultados para o usuário."
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SubagentFilter {
    #[default]
    All,
    Active,
    Errors,
}

#[derive(Default)]
pub(super) struct SubagentStreamMd {
    pub stable_bytes: usize,
    pub stable_blocks: Vec<MdBlock>,
    pub tail_blocks: Vec<MdBlock>,
    pub prefix_hash: u64,
    pub last_len: usize,
    pub last_seq: u64,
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
    /// Rascunho do campo de mensagem por `(session_id, subagent_id)` para não vazar entre sessões.
    pub drafts: HashMap<(u64, String), String>,
    /// Conversas cujo painel já abriu sozinho para os subagentes ativos de agora; sai quando
    /// todos terminam, para o próximo lote abrir de novo.
    pub panel_opened: HashSet<u64>,
    /// Cache incremental de Markdown em streaming por `(session_id, subagent_id)`.
    pub live_md: HashMap<(u64, String), SubagentStreamMd>,
    /// Filtro ativo na aba `WsTab::Subagents`.
    pub filter: SubagentFilter,
    /// Confirmação em dois passos para "Cancelar todos": `(session_id, instante_do_primeiro_clique)`.
    pub cancel_all_confirm: Option<(u64, Instant)>,
    /// Última revisão de `SUBAGENT_USAGE_REV` já sincronizada para `Session::subagent_tokens`.
    pub usage_rev: u64,
}

impl SubagentUiState {
    pub(super) fn draft_mut(&mut self, sid: u64, sub_id: &str) -> &mut String {
        if self.drafts.len() >= 24 && !self.drafts.contains_key(&(sid, sub_id.to_string())) {
            self.drafts.retain(|(s, _), v| *s == sid && !v.is_empty());
            if self.drafts.len() >= 24
                && let Some(evict) = self
                    .drafts
                    .iter()
                    .find(|(_, v)| v.is_empty())
                    .or_else(|| self.drafts.iter().next())
                    .map(|(k, _)| k.clone())
            {
                self.drafts.remove(&evict);
            }
        }
        self.drafts.entry((sid, sub_id.to_string())).or_default()
    }

    pub(super) fn clear_draft(&mut self, sid: u64, sub_id: &str) {
        self.drafts.remove(&(sid, sub_id.to_string()));
    }
}

mod panel;
mod rows;
#[cfg(test)]
mod tests;

use rows::*;

#[cfg(test)]
pub(super) fn json_trimmed<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn subagent_now_line(sub: &SubagentInfo) -> Option<String> {
    Some(match sub.status {
        s if s.is_terminal() => return None,
        SubagentStatus::Paused => "Pausado".to_string(),
        SubagentStatus::Queued => "Aguardando vaga".to_string(),
        _ => match sub.steps.iter().rev().find(|s| s.running) {
            // O passo em andamento diz mais (e oscila menos) que a última linha de saída dele.
            Some(step) => {
                let verb = ToolKind::from_name(&step.name)
                    .running_verb()
                    .unwrap_or(&step.name);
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
            None => sub
                .activity
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Trabalhando…")
                .to_string(),
        },
    })
}

fn extract_subagent_id_from_output(output: Option<&str>) -> Option<String> {
    let trimmed = output?.trim_start();
    // Formatos emitidos por `slim-core`: `[subagent sub-1 · ...]` ou `Subagente sub-1 ...`.
    if let Some(id) = trimmed
        .strip_prefix("[subagent ")
        .and_then(|r| r.split_whitespace().next())
    {
        return Some(id.trim_end_matches(']').to_owned());
    }
    trimmed
        .strip_prefix("Subagente ")
        .and_then(|r| r.split_whitespace().next())
        .filter(|id| id.starts_with("sub-"))
        .map(|id| id.trim_end_matches(['.', ',', ':']).to_owned())
}

/// Remove prefixo de escopo de turno adicionado por `slim-cli` (ex.: `run-1:call_abc` -> `call_abc`).
fn strip_run_scope(call_id: &str) -> &str {
    match call_id.split_once(':') {
        Some((prefix, raw))
            if !raw.is_empty() && (prefix.starts_with("run-") || prefix.starts_with("turn-")) =>
        {
            raw
        }
        _ => call_id,
    }
}

/// Associa um passo `subagent` / `subagent_control` usando metadados cacheados em `ToolFacts`,
/// priorizando `tool_call_id` (exato ou sem prefixo `run-N:`, sem colisão de `role`), depois `id`,
/// depois `role`.
pub(in crate::app) fn match_tool_subagent_cached<'a>(
    call_id: &str,
    meta: Option<&SubagentToolMeta>,
    output: Option<&str>,
    live: &'a [SubagentInfo],
) -> Option<&'a SubagentInfo> {
    if live.is_empty() {
        return None;
    }
    if !call_id.is_empty() {
        let raw_call_id = strip_run_scope(call_id);
        if let Some(found) = live.iter().find(|s| {
            s.tool_call_id
                .as_deref()
                .is_some_and(|cid| cid == call_id || cid == raw_call_id)
        }) {
            return Some(found);
        }
    }
    if let Some(id) = meta
        .and_then(|m| m.id.as_deref())
        .map(str::to_owned)
        .or_else(|| extract_subagent_id_from_output(output))
        && let Some(found) = live.iter().find(|s| s.id == id)
    {
        return Some(found);
    }
    let role = meta.and_then(|m| m.role.as_deref())?;
    live.iter()
        .rev()
        .find(|s| s.role.trim().eq_ignore_ascii_case(role))
}

/// Associa um passo `subagent` / `subagent_control` do histórico ao seu `SubagentInfo` vivo.
#[cfg(test)]
pub(in crate::app) fn match_tool_subagent<'a>(
    input: &str,
    output: Option<&str>,
    live: &'a [SubagentInfo],
) -> Option<&'a SubagentInfo> {
    let parsed = serde_json::from_str::<serde_json::Value>(input).ok();
    let meta = parsed.as_ref().map(|v| SubagentToolMeta {
        id: json_trimmed(v, "id").map(str::to_owned),
        role: json_trimmed(v, "role").map(str::to_owned),
        action: json_trimmed(v, "action").map(str::to_owned),
        description: json_trimmed(v, "description").map(str::to_owned),
        prompt: json_trimmed(v, "prompt").map(str::to_owned),
    });
    match_tool_subagent_cached("", meta.as_ref(), output, live)
}

/// Verbo e alvo limpos em PT-BR a partir de `SubagentToolMeta` já cacheado (zero JSON por quadro).
pub(in crate::app) fn subagent_tool_label_from_meta(
    name: &str,
    meta: &SubagentToolMeta,
    running: bool,
) -> Option<(&'static str, String)> {
    if name.eq_ignore_ascii_case("subagent_control") {
        let action = meta.action.as_deref().unwrap_or("");
        let id = meta.id.as_deref().unwrap_or("").to_owned();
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
    if ["subagent", "task", "agent"]
        .iter()
        .any(|k| name.eq_ignore_ascii_case(k))
    {
        let role = meta.role.as_deref().or(meta.description.as_deref())?;
        return Some(("Subagente", elide_chars(role, 72)));
    }
    None
}

/// Verbo e alvo limpos em PT-BR para chamadas `subagent` / `subagent_control` na conversa pai.
#[cfg(test)]
pub(in crate::app) fn subagent_tool_label(
    name: &str,
    input: &str,
    running: bool,
) -> Option<(&'static str, String)> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let meta = SubagentToolMeta {
        id: json_trimmed(&v, "id").map(str::to_owned),
        role: json_trimmed(&v, "role").map(str::to_owned),
        action: json_trimmed(&v, "action").map(str::to_owned),
        description: json_trimmed(&v, "description").map(str::to_owned),
        prompt: json_trimmed(&v, "prompt").map(str::to_owned),
    };
    subagent_tool_label_from_meta(name, &meta, running)
}

/// Nota curta exibida à direita da linha colapsada do subagente na conversa principal.
pub(in crate::app) fn subagent_inline_note(sub: &SubagentInfo) -> String {
    let steps = (!sub.steps.is_empty()).then(|| plural(sub.steps.len(), "passo", "passos"));
    let head = if let Some(now) = subagent_now_line(sub) {
        elide_chars(&now, 42)
    } else {
        match sub.status {
            SubagentStatus::Completed => "Concluído",
            SubagentStatus::Failed => "Falhou",
            SubagentStatus::Cancelled => "Cancelado",
            _ => "",
        }
        .to_owned()
    };
    match (head.is_empty(), steps) {
        (false, Some(st)) => format!("{head} · {st}"),
        (false, None) => head,
        (true, Some(st)) => st,
        (true, None) => String::new(),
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
