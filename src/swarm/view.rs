//! O que o painel do swarm mostra, calculado a partir do quadro e do registro (sem tela): os
//! grupos de posts do Quadro, o grafo de quem falou com quem com o replay, e o resumo do
//! narrador (`view.json`). Tudo determinístico: o mesmo quadro dá o mesmo desenho.

use super::board::{Entry, Kind};
use super::mentions::{COORDINATOR, Via};
use super::roster::{Role, Roster};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Posts seguidos do mesmo autor em menos disto ficam num grupo só.
pub const GROUP_GAP_MS: u64 = 10 * 60 * 1000;
/// Tamanho máximo do `view.json`.
pub const VIEW_MAX: usize = 64 * 1024;

/// Linhas que aparecem no Quadro: posts e avisos do app (pedidos, respostas e mudanças no
/// registro ficam na aba Dados).
pub fn shown(e: &Entry) -> bool {
    matches!(e.kind, Kind::Post | Kind::Note)
}

/// O post abre um grupo novo: muda o autor (ou de post para aviso do app) ou o canal, ou passaram
/// mais de 10 min desde o anterior.
pub fn starts_group(prev: Option<&Entry>, e: &Entry) -> bool {
    prev.is_none_or(|prev| {
        prev.from != e.from
            || prev.kind != e.kind
            || prev.channel != e.channel
            || e.at_ms.saturating_sub(prev.at_ms) > GROUP_GAP_MS
    })
}

/// Índices (em `posts`) em que começa um grupo (o painel usa `starts_group` post a post).
#[cfg(test)]
pub fn group_starts(posts: &[&Entry]) -> Vec<usize> {
    (0..posts.len())
        .filter(|&i| starts_group(i.checked_sub(1).map(|k| posts[k]), posts[i]))
        .collect()
}

/// O post passa pelo filtro: texto procurado (sem diferenciar maiúsculas) e agente (de ou para).
pub fn matches(e: &Entry, query: &str, agent: Option<&str>) -> bool {
    let by_agent = agent.is_none_or(|a| e.from == a || e.mentions.iter().any(|m| m.to == a));
    by_agent
        && (query.is_empty() || e.text.to_lowercase().contains(query) || e.from.contains(query))
}

/// O post é uma chamada entre `a` e `b`, num sentido ou no outro (a seta do grafo).
pub fn between(e: &Entry, a: &str, b: &str) -> bool {
    (e.from == a && e.mentions.iter().any(|m| m.to == b))
        || (e.from == b && e.mentions.iter().any(|m| m.to == a))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    /// Posição num quadrado de -1 a 1 (o coordenador no centro, os outros em volta).
    pub pos: (f32, f32),
    pub posts: u32,
    /// Postou sem mencionar ninguém (contorno pontilhado).
    pub plain_posts: u32,
    pub removed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub count: u32,
    /// Só por `@all` (tracejada).
    pub broadcast: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Posts contados e o tempo entre o primeiro e o último, em ms.
    pub posts: usize,
    pub span_ms: u64,
}

/// Onde cada agente fica: o coordenador no centro e os outros num círculo, na ordem em que
/// entraram (inclusive os removidos, para ninguém mudar de lugar quando alguém sai).
pub fn layout(roster: &Roster) -> Vec<(String, (f32, f32))> {
    let around: Vec<&str> = roster
        .members
        .iter()
        .filter(|m| m.spec.role != Role::Coordinator)
        .map(|m| m.spec.name.as_str())
        .collect();
    let mut out: Vec<(String, (f32, f32))> = Vec::with_capacity(roster.members.len());
    if roster.get(COORDINATOR).is_some() {
        out.push((COORDINATOR.to_string(), (0.0, 0.0)));
    }
    let n = around.len().max(1) as f32;
    for (i, name) in around.iter().enumerate() {
        // Começa em cima e segue no sentido horário.
        let a = std::f32::consts::TAU * i as f32 / n - std::f32::consts::FRAC_PI_2;
        out.push((name.to_string(), (a.cos() * 0.82, a.sin() * 0.82)));
    }
    out
}

/// O grafo com os posts até `upto` (número da linha, inclusive). Os nós são sempre todos os do
/// registro: no replay só as contagens e as setas mudam.
pub fn graph(entries: &[Entry], roster: &Roster, upto: u64) -> Graph {
    let mut nodes: Vec<Node> = layout(roster)
        .into_iter()
        .map(|(name, pos)| Node {
            removed: roster.get(&name).is_some_and(|m| m.removed),
            name,
            pos,
            posts: 0,
            plain_posts: 0,
        })
        .collect();
    let mut node_idx: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate() {
        node_idx.insert(n.name.clone(), i);
    }
    let mut edges: BTreeMap<(usize, usize), (u32, u32)> = BTreeMap::new();
    let (mut first, mut last, mut posts) = (0u64, 0u64, 0usize);
    for e in entries
        .iter()
        .filter(|e| e.kind == Kind::Post && e.n <= upto)
    {
        let Some(&from_i) = node_idx.get(&e.from) else {
            continue;
        };
        let node = &mut nodes[from_i];
        node.posts += 1;
        if e.mentions.is_empty() {
            node.plain_posts += 1;
        }
        posts += 1;
        if first == 0 {
            first = e.at_ms;
        }
        last = e.at_ms;
        for m in &e.mentions {
            let Some(&to_i) = node_idx.get(&m.to) else {
                continue;
            };
            let slot = edges.entry((from_i, to_i)).or_default();
            slot.0 += 1;
            if m.via == Via::All {
                slot.1 += 1;
            }
        }
    }
    let edges = edges
        .into_iter()
        .map(|((from_i, to_i), (count, all))| Edge {
            from: nodes[from_i].name.clone(),
            to: nodes[to_i].name.clone(),
            count,
            broadcast: all == count,
        })
        .collect();
    Graph {
        nodes,
        edges,
        posts,
        span_ms: last.saturating_sub(first),
    }
}

/// Os pontos do replay: o número de cada post, em ordem.
pub fn replay_points(entries: &[Entry]) -> Vec<u64> {
    entries
        .iter()
        .filter(|e| e.kind == Kind::Post)
        .map(|e| e.n)
        .collect()
}

/// Quanto esperar (ms) entre o ponto `i` e o seguinte: ritmo uniforme, ou o tempo real entre os
/// posts encolhido para caber entre 150 ms e 3 s. A velocidade divide o resultado.
pub fn replay_delay_ms(
    entries: &[Entry],
    points: &[u64],
    i: usize,
    uniform: bool,
    speed: f32,
) -> u64 {
    let base = if uniform {
        600.0
    } else {
        let at = |n: u64| {
            entries
                .binary_search_by_key(&n, |e| e.n)
                .ok()
                .map_or_else(
                    || entries.iter().find(|e| e.n == n).map_or(0, |e| e.at_ms),
                    |idx| entries[idx].at_ms,
                )
        };
        match (points.get(i), points.get(i + 1)) {
            (Some(a), Some(b)) => {
                (at(*b).saturating_sub(at(*a)) as f32 / 20.0).clamp(150.0, 3000.0)
            }
            _ => 600.0,
        }
    };
    (base / speed.clamp(0.25, 8.0)) as u64
}

/// "3 min", "42 s", "1 h 05 min".
pub use crate::fmt::span_text;

// ---------- resumo do narrador ----------

/// Estado de uma frente de trabalho.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrontState {
    Queued,
    Active,
    Blocked,
    Review,
    Done,
    Failed,
}

impl FrontState {
    pub fn parse(s: &str) -> Option<FrontState> {
        Some(match s.trim().to_lowercase().as_str() {
            "queued" => FrontState::Queued,
            "active" => FrontState::Active,
            "blocked" => FrontState::Blocked,
            "review" | "in review" => FrontState::Review,
            "done" => FrontState::Done,
            "failed" => FrontState::Failed,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            FrontState::Queued => "Na fila",
            FrontState::Active => "Ativa",
            FrontState::Blocked => "Bloqueada",
            FrontState::Review => "Em revisão",
            FrontState::Done => "Feita",
            FrontState::Failed => "Falhou",
        }
    }
}

/// Um item do resumo: o texto e o que ele cita (`#12` ou `@agente`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub text: String,
    pub cite: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Front {
    pub state: FrontState,
    pub title: String,
    pub cite: String,
}

/// O resumo do swarm escrito pelo narrador.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub fronts: Vec<Front>,
    #[serde(default)]
    pub attention: Vec<Item>,
    #[serde(default)]
    pub risks: Vec<Item>,
    /// Post do narrador de onde o resumo saiu.
    #[serde(default)]
    pub from_n: u64,
}

/// Tamanho máximo de cada texto do resumo (objetivo, fase, título, item).
pub const TEXT_MAX: usize = 600;

/// `#12` ou `@nome`, e nada mais.
pub fn is_cite(s: &str) -> bool {
    let s = s.trim();
    match s.as_bytes().first() {
        // Um número que cabe: `#99999999999999999999999` não é citação de post nenhum.
        Some(b'#') => s[1..].bytes().all(|b| b.is_ascii_digit()) && s[1..].parse::<u64>().is_ok(),
        Some(b'@') => super::mentions::check_name(&s[1..]).is_ok() || &s[1..] == COORDINATOR,
        _ => false,
    }
}

impl View {
    /// Todo item cita um post ou um agente; textos limitados.
    pub fn check(&self) -> Result<(), String> {
        if self.goal.len() > TEXT_MAX || self.phase.len() > TEXT_MAX {
            return Err("objetivo ou fase longos demais".into());
        }
        let cites = self.fronts.iter().map(|f| (&f.title, &f.cite)).chain(
            self.attention
                .iter()
                .chain(&self.risks)
                .map(|i| (&i.text, &i.cite)),
        );
        for (text, cite) in cites {
            if text.trim().is_empty() {
                return Err("item sem texto".into());
            }
            if text.len() > TEXT_MAX {
                return Err("item longo demais".into());
            }
            if !is_cite(cite) {
                return Err(format!(
                    "o item {text:?} não cita um post (#n) nem um agente (@nome)"
                ));
            }
        }
        if self.fronts.len() + self.attention.len() + self.risks.len() > 200 {
            return Err("itens demais".into());
        }
        Ok(())
    }
}

/// Lê um `view.json`: no máximo 64 KB, JSON no formato de `View`, todo item com citação.
pub fn validate_view(bytes: &[u8]) -> Result<View, String> {
    if bytes.len() > VIEW_MAX {
        return Err(format!(
            "o resumo tem {} bytes, acima do limite de {VIEW_MAX}",
            bytes.len()
        ));
    }
    let v: View = serde_json::from_slice(bytes).map_err(|e| format!("resumo ilegível: {e}"))?;
    v.check()?;
    Ok(v)
}

/// Monta o resumo a partir de um post do narrador, linha a linha:
/// `goal: …`, `phase: …`, `front: <estado> | <título> | <#n ou @nome>`,
/// `attention: <texto> | <citação>`, `risk: <texto> | <citação>`. Linhas que não seguem o formato
/// (ou sem citação) são ignoradas. Sem a linha `goal:`, o post não é um resumo: um post qualquer
/// do narrador com `phase: done` no meio não apaga o resumo que estava na tela.
pub fn parse_view(text: &str, from_n: u64) -> Option<View> {
    let mut v = View {
        from_n,
        ..View::default()
    };
    for line in text.lines() {
        let line = line.trim().trim_start_matches(['-', '*']).trim();
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
        let item = |parts: &[&str]| match parts {
            [text, cite] if !text.is_empty() && is_cite(cite) => Some(Item {
                text: text.to_string(),
                cite: cite.to_string(),
            }),
            _ => None,
        };
        match key.trim().to_lowercase().as_str() {
            "goal" if !rest.trim().is_empty() => v.goal = rest.trim().to_string(),
            "phase" if !rest.trim().is_empty() => v.phase = rest.trim().to_string(),
            "front" => match parts.as_slice() {
                [state, title, cite] if !title.is_empty() && is_cite(cite) => {
                    match FrontState::parse(state) {
                        Some(state) => v.fronts.push(Front {
                            state,
                            title: title.to_string(),
                            cite: cite.to_string(),
                        }),
                        None => continue,
                    }
                }
                _ => continue,
            },
            "attention" => v.attention.extend(item(&parts)),
            "risk" => v.risks.extend(item(&parts)),
            _ => continue,
        }
    }
    (!v.goal.is_empty() && v.check().is_ok()).then_some(v)
}

/// O resumo mais novo: o último post de um narrador que segue o formato.
pub fn latest_view(entries: &[Entry], roster: &Roster) -> Option<View> {
    entries
        .iter()
        .rev()
        .filter(|e| {
            e.kind == Kind::Post
                && roster
                    .get(&e.from)
                    .is_some_and(|m| m.spec.role == Role::Narrator)
        })
        .find_map(|e| parse_view(&e.text, e.n))
}

/// Grava o `view.json` do swarm (troca atômica); recusa o que não passa na validação.
pub fn save_view(dir: &Path, v: &View) -> Result<(), String> {
    v.check()?;
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    if bytes.len() > VIEW_MAX {
        return Err(format!(
            "o resumo tem {} bytes, acima do limite de {VIEW_MAX}",
            bytes.len()
        ));
    }
    crate::store::write_atomic(&dir.join("view.json"), &bytes).map_err(|e| e.to_string())
}
