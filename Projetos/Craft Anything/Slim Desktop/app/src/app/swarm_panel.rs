//! Painel do swarm (no lugar do painel do projeto): Quadro, Agentes, Grafo com replay, Resumo e
//! Dados. O que cada aba mostra é calculado em `crate::swarm::view`; aqui fica só o desenho e as
//! ações da pessoa (responder um pedido, trocar modelo, integrar, remover).

use super::*;
use crate::swarm::board::{Entry as Line, Kind as LineKind};
use crate::swarm::engine::{Engine, Host, State};
use crate::swarm::mentions::COORDINATOR;
use crate::swarm::roster::{LandState, Role, Workspace};
use crate::swarm::view::{self, FrontState, Graph, View};
use crate::swarm::worktree::FileStat;
use eframe::egui::{
    Align2, CursorIcon, Label, Painter, Popup, PopupCloseBehavior, Pos2, Rect, ScrollArea, Shape,
    TextFormat, WidgetInfo, pos2,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SwarmTab {
    #[default]
    Board,
    Agents,
    Graph,
    Summary,
    Data,
}

mod agents;
mod board;
mod graph;
#[cfg(test)]
pub(in crate::app) mod tests;
mod widgets;

#[cfg(test)]
pub(in crate::app) use widgets::Act;
use widgets::*;
pub(in crate::app) use widgets::{
    alloc_dot_pulse, appear, f_cap, f_sm, lbl, lbl_m, lbl_t, lbl_w, ltr, paint_live_pulse,
    paint_state_dot, row_hover, rtl, state_label, tabular,
};

pub(super) type DataRosterLinesCache = ((String, usize, usize, bool, u64), Rc<[String]>);
pub(super) type BoardJobKey = (String, i32, Color32, Color32, Color32, bool, i32);
pub(super) type BoardJobVal = Rc<(egui::text::LayoutJob, Vec<(std::ops::Range<usize>, u64)>)>;
/// Cache de `LayoutJob` + referências clicáveis das linhas visíveis do Quadro.
/// Nunca guarda `Arc<Galley>` entre quadros porque o atlas de fontes do egui pode realocar
/// texturas e invalidar UVs; `painter.layout_job(job.clone())` acerta o `GalleyCache` interno do egui.
#[derive(Default)]
pub(super) struct BoardJobCache {
    pub(super) key: Option<BoardJobKey>,
    pub(super) entries: HashMap<(u64, Color32), BoardJobVal>,
}
pub(super) struct StripTokensCache {
    pub(super) swarm: String,
    pub(super) head: u64,
    pub(super) working: usize,
    pub(super) members: usize,
    pub(super) usage_rev: u64,
    pub(super) base_sig: u64,
    pub(super) at: Instant,
    pub(super) tokens: u64,
    pub(super) weighted: u64,
}
pub(super) struct BoardMetaCache {
    pub(super) swarm: String,
    pub(super) head: u64,
    pub(super) post_count: usize,
    pub(super) narrators: Rc<HashSet<String>>,
    pub(super) parsed_views: Rc<HashMap<u64, Option<View>>>,
}

pub(super) struct SwarmUi {
    /// De que swarm é o estado abaixo (busca, filtro, replay…).
    pub(super) swarm: String,
    pub open: bool,
    pub tab: SwarmTab,
    pub(super) query: String,
    pub(super) agent: Option<String>,
    pub(super) pair: Option<String>,
    pub(super) channel: Option<String>,
    pub(super) follow: bool,
    pub(super) agents_query: String,
    pub(super) show_removed: bool,
    /// Até que post a pessoa já viu, por swarm.
    pub(super) seen: HashMap<String, u64>,
    /// Primeiro post novo (divisor "Novas"), fixo enquanto o Quadro fica na tela.
    pub(super) news: Option<(String, u64)>,
    /// Último quadro em que o Quadro foi desenhado.
    pub(super) board_frame: Option<u64>,
    /// Posts depois deste número chegaram com o Quadro na tela, no instante dado: entram suaves.
    pub(super) arrival: Option<(u64, f64)>,
    pub(super) jump: Option<u64>,
    pub(super) flash: Option<(u64, f64)>,
    rows: BoardRows,
    replay: Option<Replay>,
    pub(super) hide_idle: bool,
    /// Sequências de avisos do app que a pessoa abriu (pelo número do primeiro aviso).
    pub(super) notes_open: HashSet<u64>,
    /// Post do replay já levado ao Quadro (para pular até ele só quando muda).
    pub(super) replay_shown: Option<u64>,
    pub(super) draw_all: bool,
    pub(super) uniform: bool,
    pub(super) speed: f32,
    pub(super) points: Option<(String, u64, Rc<[u64]>)>,
    pub(super) graph: Option<(String, u64, u64, Rc<Graph>)>,
    /// Post cujas chamadas correm pelas setas do grafo (o mais novo, ou o do replay) e desde quando.
    pub(super) edge_pulse: Option<(u64, f64)>,
    pub(super) data_roster: bool,
    pub(super) data_roster_lines: Option<DataRosterLinesCache>,
    pub(super) summary: Option<(String, u64, Result<Option<View>, String>)>,
    /// Agente para onde a lista de agentes rola (ir ao próximo pedido pendente).
    pub(super) scroll_to: Option<String>,
    /// Aba desenhada no último quadro (os testes conferem por aqui).
    #[cfg(test)]
    pub drawn: Option<SwarmTab>,
    #[cfg(test)]
    pub drawn_rows: usize,
    /// Número do primeiro post desenhado no Quadro.
    #[cfg(test)]
    pub drawn_first: u64,
    /// Prévia do que entra ao integrar, por (sessão, commit pedido): roda `git` uma vez só em background.
    pub(super) diffs: HashMap<(u64, String), DiffStat>,
    pub(super) diff_rx: HashMap<(u64, String), std::sync::mpsc::Receiver<DiffStat>>,
    /// Sessões com a lista de arquivos da prévia aberta.
    pub(super) diff_open: HashSet<u64>,
    /// Swarms que já avisaram que estão perto do teto.
    pub(super) warned: HashSet<String>,
    /// Rascunho dos limites (teto, máximo de agentes) enquanto o menu está aberto.
    pub(super) limits: Option<[String; 2]>,
    /// Posts e novos por canal ("" = quadro aberto), por (swarm, último post, divisor "Novas").
    chan_counts: Option<(String, u64, u64, Rc<[ChannelCount]>)>,
    /// Cache por `(swarm, head)` de contagem de posts, narradores e resumos parseados.
    pub(super) board_meta: Option<BoardMetaCache>,
    /// Cache de `LayoutJob` + referências clicáveis das linhas visíveis do Quadro (evita
    /// `board_display_text` + `post_job` a 60 FPS durante animações de pulso).
    pub(super) post_jobs: BoardJobCache,
    /// Cache curto de tokens totais/ponderados da faixa `swarm_strip` (evita consultar `LIVE_CONTEXT`
    /// por membro a cada quadro).
    pub(super) strip_tokens: Option<StripTokensCache>,
    /// Quem tem trabalho por integrar, para o cartão de concluído, por (swarm, último post):
    /// roda `git` por agente em background, então não trava a UI.
    pub(super) done_left: Option<(String, u64, Rc<[String]>)>,
    pub(super) done_left_rx: Option<(String, u64, std::sync::mpsc::Receiver<Vec<String>>)>,
    /// A pessoa escondeu o cartão de concluído.
    pub(super) done_hidden: bool,
    /// Pastas de swarms vistos ou desalojados neste `App` (isolamento por teste em `swarm_pump`).
    pub(super) evicted_dirs: HashSet<PathBuf>,
}

type DiffStat = Result<(Vec<FileStat>, usize), String>;

impl SwarmUi {
    /// O painel passou a mostrar outro swarm: busca, filtro, replay e saltos eram do anterior.
    pub(super) fn enter(&mut self, swarm: &str) {
        if self.swarm == swarm {
            return;
        }
        *self = SwarmUi {
            swarm: swarm.to_string(),
            open: self.open,
            tab: self.tab,
            seen: std::mem::take(&mut self.seen),
            warned: std::mem::take(&mut self.warned),
            hide_idle: self.hide_idle,
            draw_all: self.draw_all,
            uniform: self.uniform,
            speed: self.speed,
            evicted_dirs: std::mem::take(&mut self.evicted_dirs),
            ..SwarmUi::default()
        };
    }

    pub(super) fn clear_filters(&mut self) {
        self.query.clear();
        self.agent = None;
        self.pair = None;
        self.channel = None;
    }
}

impl Default for SwarmUi {
    fn default() -> Self {
        Self {
            swarm: String::new(),
            open: false,
            tab: SwarmTab::Board,
            query: String::new(),
            agent: None,
            pair: None,
            channel: None,
            follow: true,
            agents_query: String::new(),
            show_removed: false,
            seen: HashMap::new(),
            news: None,
            board_frame: None,
            arrival: None,
            jump: None,
            flash: None,
            rows: BoardRows::default(),
            replay: None,
            hide_idle: false,
            notes_open: HashSet::new(),
            replay_shown: None,
            draw_all: true,
            uniform: true,
            speed: 1.0,
            points: None,
            graph: None,
            edge_pulse: None,
            data_roster: false,
            data_roster_lines: None,
            summary: None,
            scroll_to: None,
            #[cfg(test)]
            drawn: None,
            #[cfg(test)]
            drawn_rows: 0,
            #[cfg(test)]
            drawn_first: 0,
            diffs: HashMap::new(),
            diff_rx: HashMap::new(),
            diff_open: HashSet::new(),
            warned: HashSet::new(),
            limits: None,
            chan_counts: None,
            board_meta: None,
            post_jobs: BoardJobCache::default(),
            strip_tokens: None,
            done_left: None,
            done_left_rx: None,
            done_hidden: false,
            evicted_dirs: HashSet::new(),
        }
    }
}

/// Fotografia ao vivo do turno em andamento de um agente de swarm.
pub(super) struct AgentLiveInfo {
    pub headline: Option<String>,
    pub preview: Option<String>,
    pub is_code: bool,
    pub elapsed: Option<String>,
    pub tokens: u64,
}

use crate::fmt::fmt_elapsed;

/// As sessões na ordem da sidebar, com os agentes de cada swarm (ativo ou encerrado em
/// `past_swarms`) logo abaixo da conversa que os coordenou.
pub(super) fn agents_under_coordinators<'a, S: AsRef<str> + 'a>(
    ids: &[u64],
    coord_swarms: impl Fn(u64) -> &'a [S],
    worker_swarm: impl Fn(u64) -> Option<&'a str>,
) -> Vec<u64> {
    let coords: HashSet<&str> = ids
        .iter()
        .flat_map(|id| coord_swarms(*id).iter().map(AsRef::as_ref))
        .collect();
    let mut buckets: HashMap<&str, Vec<u64>> = HashMap::new();
    for &id in ids {
        if let Some(sw) = worker_swarm(id)
            && coords.contains(sw)
        {
            buckets.entry(sw).or_default().push(id);
        }
    }
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some(sw) = worker_swarm(id)
            && coords.contains(sw)
        {
            continue;
        }
        out.push(id);
        let owned = coord_swarms(id);
        if !owned.is_empty() {
            let mut team = Vec::new();
            for sw in owned {
                if let Some(members) = buckets.remove(sw.as_ref()) {
                    team.extend(members);
                }
            }
            if !team.is_empty() {
                team.sort_unstable();
                out.extend(team);
            }
        }
    }
    out
}

/// As sessões na ordem da sidebar, com os agentes de cada swarm logo abaixo do coordenador
/// deles (na ordem em que foram criados). `link`: (swarm, é o coordenador) de uma sessão de swarm.
/// Agente cujo coordenador não está na lista fica onde estava.
#[cfg(test)]
pub(super) fn agents_under_coordinator(
    ids: &[u64],
    link: impl Fn(u64) -> Option<(String, bool)>,
) -> Vec<u64> {
    let links: Vec<_> = ids.iter().map(|id| link(*id)).collect();
    let coords: HashSet<&str> = links
        .iter()
        .flatten()
        .filter(|(_, c)| *c)
        .map(|(s, _)| s.as_str())
        .collect();
    let mut out = Vec::with_capacity(ids.len());
    for (id, l) in ids.iter().zip(&links) {
        match l {
            Some((swarm, false)) if coords.contains(swarm.as_str()) => continue,
            Some((swarm, true)) => {
                out.push(*id);
                let mut team: Vec<u64> = ids
                    .iter()
                    .zip(&links)
                    .filter(|(_, x)| matches!(x, Some((s, false)) if s == swarm))
                    .map(|(i, _)| *i)
                    .collect();
                team.sort_unstable();
                out.extend(team);
            }
            _ => out.push(*id),
        }
    }
    out
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn agents_under_coordinators_orders_multiple_coordinators_past_swarms_and_orphans() {
        // Coordinators:
        //   1 owns past "s1-old" (and duplicate "s1-old") + active "s1-new"
        //   5 owns past "s2-old" + active "s2-new"
        // Workers:
        //   30 in "s1-old", 10 in "s1-new", 20 in "s1-old" -> sorted combined under 1: [10, 20, 30]
        //   60 in "s2-old", 40 in "s2-new" -> sorted combined under 5: [40, 60]
        // Orphan worker (coordinator not in `ids`): 77 in "missing-coord" -> stays in place
        // Plain sessions: 2, 99 -> stay in place
        let ids = [30, 2, 77, 1, 60, 10, 5, 20, 99, 40];
        let c1 = ["s1-old", "s1-new", "s1-old"];
        let c5 = ["s2-old", "s2-new"];
        let owned = |id: u64| -> &[&str] {
            match id {
                1 => &c1,
                5 => &c5,
                _ => &[],
            }
        };
        let worker = |id: u64| match id {
            10 => Some("s1-new"),
            20 | 30 => Some("s1-old"),
            40 => Some("s2-new"),
            60 => Some("s2-old"),
            77 => Some("missing-coord"),
            _ => None,
        };
        assert_eq!(
            agents_under_coordinators(&ids, owned, worker),
            vec![2, 77, 1, 10, 20, 30, 5, 40, 60, 99]
        );
    }
}
