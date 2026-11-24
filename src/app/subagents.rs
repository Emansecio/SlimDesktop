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
            None => match sub.activity.lines().map(str::trim).find(|l| !l.is_empty()) {
                Some(line) => line.to_string(),
                None => "Trabalhando…".to_string(),
            },
        },
    })
}
