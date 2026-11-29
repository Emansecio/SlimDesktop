use super::*;

pub(super) const TABS: [SwarmTab; 4] = [
    SwarmTab::Board,
    SwarmTab::Agents,
    SwarmTab::Graph,
    SwarmTab::Summary,
];
/// Velocidades do replay.
pub(super) const SPEEDS: [(f32, &str); 4] = [(0.5, "0,5×"), (1.0, "1×"), (2.0, "2×"), (4.0, "4×")];
/// Um post maior que isto aparece cortado no Quadro (inteiro na aba Dados).
pub(super) const POST_SHOWN_MAX: usize = 4000;
/// Até que tamanho um pedido de permissão aparece inteiro na aba Agentes (e pode ser permitido dali).
pub(super) const ASK_SHOWN_MAX: usize = 400;
/// Medidas das linhas do Quadro: recuo do texto (placa do autor), coluna do número, cabeçalho do
/// grupo, divisor "Novas" e o vão entre posts.
pub(super) const GUTTER_L: f32 = 34.0;
pub(super) const GUTTER_R: f32 = 50.0;
pub(super) const NEWS_H: f32 = 26.0;
/// Linha de avisos do app recolhidos ("3 avisos do app").
pub(super) const FOLD_H: f32 = 30.0;
pub(super) const BODY: f32 = theme::FS_UI;

/// Medidas que mudam com a densidade (o ajuste de Aparência, o mesmo da conversa): cabeçalho do grupo, vão entre posts e altura da
/// linha do texto (em múltiplos do corpo).
#[derive(Clone, Copy)]
pub(super) struct Density {
    pub(super) head: f32,
    pub(super) gap: f32,
    pub(super) line: f32,
}

pub(super) const COMFY: Density = Density {
    head: 30.0,
    gap: 6.0,
    line: theme::CHAT_COMFY.line_height,
};
pub(super) const COMPACT: Density = Density {
    head: 24.0,
    gap: 2.0,
    line: theme::CHAT_COMPACT.line_height,
};

pub(super) fn density(compact: bool) -> Density {
    if compact { COMPACT } else { COMFY }
}
/// Onde fica guardado se a busca do Quadro está aberta (um `bool`) e o pedido de foco (um `()`).
pub(super) fn board_search_id() -> Id {
    Id::unique("swarm-busca")
}

/// Lado da placa com as iniciais na linha de um agente.
pub(super) const AGENT_PLATE: f32 = 30.0;
/// Caixa do ponto que pulsa na faixa "ao vivo" do Quadro.
pub(super) const LIVE_DOT: f32 = 10.0;
/// Quantos pedidos a fila "Precisa de você" mostra; os outros aparecem na linha do agente.
pub(super) const QUEUE_SHOWN: usize = 3;
/// Tempo por quadro para medir posts ainda não medidos (um quadro tem 16 ms).
pub(super) const MEASURE_BUDGET: Duration = Duration::from_millis(5);
/// Quanto tempo o post para onde se pulou fica marcado.
pub(super) const FLASH_S: f64 = 1.6;
/// Entrada de um post que chega com o Quadro na tela: esmaece e sobe isto em px.
pub(super) const ENTER_RISE: f32 = 6.0;

pub(super) struct Replay {
    /// Índice em `points` do post mostrado.
    pub(super) i: usize,
    pub(super) playing: bool,
    /// Quando (tempo do egui) passa ao próximo.
    pub(super) due: f64,
}

#[derive(Clone, PartialEq)]
pub(super) struct RowsKey {
    pub(super) swarm: String,
    pub(super) query: String,
    pub(super) agent: Option<String>,
    /// Com `agent`: só as chamadas entre os dois (clique numa seta do grafo).
    pub(super) pair: Option<String>,
    pub(super) channel: Option<String>,
    pub(super) width: u32,
    pub(super) news: u64,
    pub(super) compact: bool,
    /// Sequências de avisos do app abertas (pelo número do primeiro).
    pub(super) open_notes: Vec<u64>,
}

pub(super) struct Row {
    /// Índice em `Engine::entries`.
    pub(super) idx: u32,
    pub(super) top: f32,
    pub(super) h: f32,
    pub(super) head: bool,
    pub(super) news: bool,
    /// Avisos do app seguidos recolhidos nesta linha (0: linha comum).
    pub(super) fold: u32,
    /// Número do último post da linha (o próprio, ou o último aviso recolhido).
    pub(super) end: u64,
}

/// As linhas do Quadro já medidas. Um post novo só mede o que chegou; mudar a busca, o filtro ou
/// a largura mede tudo de novo.
#[derive(Default)]
pub(super) struct BoardRows {
    pub(super) key: Option<RowsKey>,
    /// Quantas linhas do quadro já foram vistas.
    pub(super) done: usize,
    /// Último post mostrado (índice em `entries`), para agrupar o seguinte.
    pub(super) last: Option<usize>,
    pub(super) news_done: bool,
    /// Número do primeiro aviso da sequência de avisos do app em curso.
    pub(super) run: Option<u64>,
    pub(super) rows: Vec<Row>,
    pub(super) total: f32,
}

/// O que a pessoa pediu num quadro, aplicado depois do desenho.
pub(super) enum Act {
    Open(u64),
    Stop(u64),
    Ask(u64, bool),
    Model(String, String),
    /// Tentar de novo o turno que acabou com erro.
    Retry(String),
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

/// Um chip de canal no Quadro.
#[derive(Debug, PartialEq)]
pub(super) struct ChannelCount {
    pub(super) name: String,
    pub(super) posts: usize,
    pub(super) new: usize,
}

/// Conta posts e novos (a partir de `news`) por canal, na ordem do registro; o quadro aberto
/// primeiro.
pub(super) fn channel_counts(
    entries: &[Line],
    channels: &[String],
    news: u64,
) -> Vec<ChannelCount> {
    let mut out: Vec<ChannelCount> = std::iter::once(String::new())
        .chain(channels.iter().cloned())
        .map(|name| ChannelCount {
            name,
            posts: 0,
            new: 0,
        })
        .collect();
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

pub(super) fn role_label(r: Role) -> &'static str {
    match r {
        Role::Coordinator => "coordenador",
        Role::Worker => "agente",
        Role::Verifier => "verificador",
        Role::Monitor => "monitor",
        Role::Narrator => "narrador",
    }
}

pub(in crate::app) fn state_label(s: State) -> &'static str {
    match s {
        State::NeedsYou => "Precisa de você",
        State::Stuck => "Parece travado",
        State::Paused => "Pausado (cota)",
        State::Working => "Trabalhando",
        State::Failed => "Falhou",
        State::Waiting => "Esperando",
        State::Removed => "Removido",
    }
}

/// Cor do estado: quem trabalha fica aceso (tinta), quem espera apagado; cor de verdade só para
/// o que pede ação (precisa de você, travado), e já dessaturada pela paleta.
pub(super) fn state_color(s: State, p: &Palette) -> Color32 {
    match s {
        State::NeedsYou | State::Paused => p.warning,
        State::Stuck | State::Failed => p.danger,
        State::Working => p.ink,
        State::Waiting | State::Removed => p.text3,
    }
}

/// Bolinha de estado: cheia para quem age agora (trabalhando, pedindo, travado), vazada para quem
/// espera; `bg` separa a bolinha do que está atrás.
pub(in crate::app) fn paint_state_dot(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    s: State,
    p: &Palette,
    bg: Color32,
) {
    painter.circle_filled(c, r + 1.5, bg);
    let color = state_color(s, p);
    match s {
        State::Working | State::NeedsYou | State::Stuck | State::Failed => {
            painter.circle_filled(c, r, color);
        }
        State::Waiting | State::Paused => {
            painter.circle_stroke(c, r - 0.6, Stroke::new(1.3, color));
        }
        State::Removed => {
            painter.circle_stroke(c, r - 0.6, Stroke::new(1.3, color.gamma_multiply(0.6)));
            painter.line_segment(
                [c - Vec2::splat(r * 0.5), c + Vec2::splat(r * 0.5)],
                Stroke::new(1.2, color.gamma_multiply(0.6)),
            );
        }
    }
}

/// Placa do agente: a inicial numa placa neutra, um degrau acima do fundo, e, com `state`, a
/// bolinha no canto. Os agentes se distinguem pelo nome, não por cor.
pub(super) fn paint_plate(
    painter: &egui::Painter,
    r: egui::Rect,
    name: &str,
    p: &Palette,
    state: Option<State>,
    bg: Color32,
) {
    let ink = if name == crate::swarm::roster::APP {
        p.text3
    } else {
        p.text2
    };
    painter.rect(
        r,
        CornerRadius::same((r.height() * 0.3) as u8),
        theme::raised_fill(p),
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    let fs = if r.height() >= 28.0 {
        theme::FS_READ
    } else if r.height() >= 20.0 {
        theme::FS_CAPTION
    } else {
        theme::FS_CAPTION - 1.5
    };
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        theme::medium(fs),
        ink,
    );
    if let Some(s) = state {
        paint_state_dot(painter, r.right_bottom() - Vec2::splat(2.5), 3.6, s, p, bg);
    }
}

/// O texto de um post: `@nome` e `#12` realçados, `código`, **negrito** e itens de lista ("- ")
/// com marcador. Devolve também onde ficam os `#n` (em letras do texto desenhado), para o clique
/// levar ao post citado. `line`: altura da linha em múltiplos do corpo.
pub(super) fn post_job(
    text: &str,
    p: &Palette,
    color: Color32,
    wrap: f32,
    line: f32,
) -> (egui::text::LayoutJob, Vec<(std::ops::Range<usize>, u64)>) {
    let text = if text.len() > POST_SHOWN_MAX {
        std::borrow::Cow::Owned(crate::text_util::clip_ellipsis_bytes(text, POST_SHOWN_MAX))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap.max(40.0);
    let plain = egui::TextFormat {
        font_id: FontId::proportional(BODY),
        color,
        line_height: Some(BODY * line),
        ..Default::default()
    };
    let hot = egui::TextFormat {
        color: p.accent,
        ..plain.clone()
    };
    let bold = egui::TextFormat {
        font_id: theme::medium(BODY),
        ..plain.clone()
    };
    let code = egui::TextFormat {
        font_id: FontId::monospace(theme::MONO),
        background: p.hover,
        ..plain.clone()
    };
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
        let span = if (i == 0 || b[i - 1] == b'\n')
            && (c == b'-' || c == b'*')
            && b.get(i + 1) == Some(&b' ')
        {
            Some((i + 2, "• ", &plain))
        } else if c == b'`' {
            find_on_line(b, i + 1, b"`")
                .filter(|close| *close > i + 1)
                .map(|close| (close + 1, &text[i + 1..close], &code))
        } else if c == b'*' && b.get(i + 1) == Some(&b'*') {
            find_on_line(b, i + 2, b"**")
                .filter(|close| *close > i + 2)
                .map(|close| (close + 2, &text[i + 2..close], &bold))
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
        let end = if boundary && (c == b'@' || c == b'#') {
            mark_end(b, i)
        } else {
            i
        };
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
pub(super) fn mark_end(b: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    if b[i] == b'@' {
        if b.get(j) == Some(&b'#') {
            j += 1;
        }
        let start = j;
        while j < b.len() && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit() || b[j] == b'-') {
            j += 1;
        }
        if j == start || !b[start].is_ascii_lowercase() {
            i
        } else {
            j
        }
    } else {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 1 || j - i > 12 { i } else { j }
    }
}

/// Primeira ocorrência de `pat` a partir de `from`, sem passar do fim da linha.
pub(super) fn find_on_line(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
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
pub(super) fn board_display_text_from_view<'a>(
    e: &'a Line,
    parsed: Option<&view::View>,
    searching: bool,
) -> std::borrow::Cow<'a, str> {
    if !searching && let Some(v) = parsed {
        let mut parts = Vec::new();
        if !v.phase.is_empty() {
            parts.push(v.phase.clone());
        }
        if !v.fronts.is_empty() {
            parts.push(plural(v.fronts.len(), "frente", "frentes"));
        }
        let detail = if parts.is_empty() {
            String::new()
        } else {
            format!(" · {}", parts.join(", "))
        };
        return std::borrow::Cow::Owned(format!("Resumo atualizado{detail}."));
    }
    std::borrow::Cow::Borrowed(&e.text)
}

pub(super) fn board_display_text<'a>(
    e: &'a Line,
    is_narrator: bool,
    searching: bool,
) -> std::borrow::Cow<'a, str> {
    let parsed = (is_narrator && !searching && e.kind == LineKind::Post)
        .then(|| view::parse_view(&e.text, e.n))
        .flatten();
    board_display_text_from_view(e, parsed.as_ref(), searching)
}

impl BoardRows {
    /// Põe as linhas em dia com o quadro: tudo de novo se a busca, o filtro ou a largura
    /// mudaram (ou o quadro recomeçou); senão só o que chegou. Medir um quadro enorme de uma vez
    /// travaria a tela: o trabalho para ao passar de `MEASURE_BUDGET` e continua no quadro
    /// seguinte. Devolve se acabou.
    pub(super) fn update(
        &mut self,
        painter: &egui::Painter,
        entries: &[Line],
        narrators: &HashSet<String>,
        key: RowsKey,
        p: &Palette,
    ) -> bool {
        if self.key.as_ref() != Some(&key) || entries.len() < self.done {
            *self = BoardRows {
                key: Some(key.clone()),
                ..BoardRows::default()
            };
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
            if !pair_ok
                || !view::shown(e)
                || !view::matches(e, &key.query, key.agent.as_deref())
                || key
                    .channel
                    .as_ref()
                    .is_some_and(|c| e.channel.as_deref().unwrap_or("") != c)
            {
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
            let body = painter
                .layout_job(post_job(&shown_text, p, p.ink, wrap, d.line).0)
                .size()
                .y;
            let h =
                if news { NEWS_H } else { 0.0 } + if head { d.head } else { 0.0 } + body + d.gap;
            self.rows.push(Row {
                idx: i as u32,
                top: self.total,
                h,
                head,
                news,
                fold: 0,
                end: e.n,
            });
            self.total += h;
            self.last = Some(i);
        }
        self.done = entries.len();
        true
    }
}

/// Soma da prévia: "+12 −3 em 2 arquivos" (binários sem linhas).
pub(super) fn diff_total(files: &[FileStat], total: usize) -> (u64, u64, String) {
    let add = files
        .iter()
        .filter_map(|f| f.added)
        .map(u64::from)
        .sum::<u64>();
    let del = files
        .iter()
        .filter_map(|f| f.removed)
        .map(u64::from)
        .sum::<u64>();
    let more = if total > files.len() {
        " (contando só os primeiros)"
    } else {
        ""
    };
    (
        add,
        del,
        format!("em {}{more}", plural(total, "arquivo", "arquivos")),
    )
}

/// Os limites escritos no menu: o teto em milhões de tokens (vazio ou 0 = sem teto) e o máximo de
/// agentes. Devolve (tokens, agentes).
pub(super) fn parse_limits(cap: &str, max: &str) -> Result<(u64, usize), String> {
    // Vírgula decimal (pontos, então, são de milhar); sem vírgula, o ponto é o decimal.
    let cap = cap.trim().replace(' ', "");
    let cap = if cap.contains(',') {
        cap.replace('.', "").replace(',', ".")
    } else {
        cap
    };
    let n: f64 = if cap.is_empty() {
        0.0
    } else {
        cap.parse()
            .map_err(|_| "Escreva o teto como número, como 20 ou 2,5.".to_string())?
    };
    if !n.is_finite() || n < 0.0 {
        return Err("O teto não pode ser negativo.".into());
    }
    let max: usize = max
        .trim()
        .parse()
        .map_err(|_| "Escreva o máximo de agentes como número inteiro.".to_string())?;
    Ok(((n * 1_000_000.0).round().min(u64::MAX as f64) as u64, max))
}

/// O teto no rascunho, em milhões de tokens.
pub(super) fn limits_draft(e: &Engine) -> [String; 2] {
    let cap = if e.meta.budget_tokens > 0 {
        let m = e.meta.budget_tokens as f64 / 1_000_000.0;
        if m.fract() == 0.0 {
            format!("{m:.0}")
        } else {
            agent::decimal_br(m, 1)
        }
    } else {
        String::new()
    };
    [cap, e.meta.max_members.to_string()]
}

/// Quanto leva o ponto que corre pela seta de uma chamada nova.
pub(super) const EDGE_PULSE_S: f64 = 0.7;

/// Um ciclo do anel em volta de quem trabalha agora.
pub(super) const PULSE_S: f64 = 1.8;

/// Anel que cresce e some em volta do ponto de quem trabalha agora: diz "ao vivo" sem piscar.
/// Nada com "Reduzir animações".
pub(in crate::app) fn paint_live_pulse(
    ui: &Ui,
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    color: Color32,
) {
    paint_pulse(ui, painter, c, r, color);
}

pub(super) fn paint_pulse(ui: &Ui, painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    if motion(ui.ctx(), 1.0) <= 0.0 {
        return;
    }
    let t = ((ui.input(|i| i.time) % PULSE_S) / PULSE_S) as f32;
    painter.circle_stroke(
        c,
        r * (1.0 + 1.6 * egui::emath::easing::cubic_out(t)),
        Stroke::new(1.2, color.gamma_multiply(0.55 * (1.0 - t))),
    );
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// 0→1 (cubic-out) desde a primeira vez que `id` foi desenhado: a entrada de algo que acabou de
/// aparecer. 1 na hora com "Reduzir animações".
pub(in crate::app) fn appear(ui: &Ui, id: Id, dur: f32) -> f32 {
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
pub(super) fn paint_fold(
    ui: &mut Ui,
    painter: &egui::Painter,
    r: egui::Rect,
    n: u32,
    first: &str,
    id: Id,
    p: &Palette,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let label = format!("{n} avisos do app");
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("{label}, recolhidos. Abrir"),
        )
    });
    let h = anim(ui, resp.id.with("hover"), resp.hovered());
    if h > 0.0 {
        painter.rect_filled(
            r,
            CornerRadius::same(theme::RADIUS_S),
            p.hover.gamma_multiply(h),
        );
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
    paint_elided(
        painter,
        egui::pos2(x + w + 6.0, mid + 0.5),
        &preview,
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
        r.right() - 24.0 - (x + w + 6.0),
    );
    paint_chevron(painter, egui::pos2(r.right() - 10.0, mid), 0.0, p.text3);
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Texto com algarismos tabulares (ver `tabular_job`) para um `Label`.
pub(in crate::app) fn tabular(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
) -> egui::text::LayoutJob {
    tabular_job(ui.painter(), text, &FontId::proportional(size), color).0
}

/// Os números do conjunto em ordem (para comparar como chave).
pub(super) fn sorted(set: &HashSet<u64>) -> Vec<u64> {
    let mut v: Vec<u64> = set.iter().copied().collect();
    v.sort_unstable();
    v
}

/// Distância de `q` ao segmento `a`–`b`.
pub(super) fn dist_to_segment(q: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 {
        ((q - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (q - (a + ab * t)).length()
}

/// O pedido aparece inteiro na aba Agentes (sem corte de `agent::clip`).
pub(super) fn fits_whole(text: &str) -> bool {
    text.len() <= ASK_SHOWN_MAX
}

/// Campo de busca das abas: lupa, contorno e a largura dada.
pub(super) fn search_box(
    ui: &mut Ui,
    p: &Palette,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    let out = egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .show(ui, |ui| {
            ui.set_width(width.max(80.0));
            ui.add(
                TextEdit::singleline(text)
                    .frame(egui::Frame::NONE.inner_margin(Margin {
                        left: 30,
                        right: 8,
                        top: 6,
                        bottom: 6,
                    }))
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(theme::FS_SMALL))
                    .hint_text(
                        RichText::new(hint)
                            .font(FontId::proportional(theme::FS_SMALL))
                            .color(p.text3),
                    ),
            )
        });
    let r = out.response.rect;
    paint_icon(
        ui.painter(),
        egui::pos2(r.left() + 16.0, r.center().y),
        "⌕",
        14.0,
        p.text3,
    );
    if out.inner.has_focus() {
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(theme::ROW_RADIUS),
            Stroke::new(1.0, p.border_strong),
            egui::StrokeKind::Inside,
        );
    }
    out.inner
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Transport {
    Start,
    Prev,
    Play,
    Pause,
    Next,
}

/// Botão do replay, desenhado à mão (triângulos e barras) no tamanho dos botões de ícone.
pub(super) fn transport(
    ui: &mut Ui,
    p: &Palette,
    kind: Transport,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(
        Vec2::splat(theme::ICON_BUTTON),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let h = anim(ui, resp.id.with("hover"), enabled && resp.hovered());
    let bg = if enabled && resp.is_pointer_button_down_on() {
        p.border
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::BUTTON_RADIUS), bg);
    }
    let color = if enabled {
        p.text2.lerp_to_gamma(p.ink, h)
    } else {
        p.text3.gamma_multiply(0.5)
    };
    let c = r.center();
    let painter = ui.painter();
    let tri = |cx: f32, right: bool| {
        let s = if right { 1.0 } else { -1.0 };
        egui::Shape::convex_polygon(
            vec![
                egui::pos2(cx - 3.5 * s, c.y - 5.0),
                egui::pos2(cx + 4.0 * s, c.y),
                egui::pos2(cx - 3.5 * s, c.y + 5.0),
            ],
            color,
            Stroke::NONE,
        )
    };
    let bar = |cx: f32| {
        egui::Shape::rect_filled(
            egui::Rect::from_center_size(egui::pos2(cx, c.y), Vec2::new(2.0, 10.0)),
            CornerRadius::same(theme::RADIUS_XXS),
            color,
        )
    };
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
pub(super) fn group_label(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    n: usize,
    open: Option<bool>,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 24.0),
        if open.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let label = format!("{text} {n}");
    let g = tracked(
        ui.painter(),
        &label,
        FontId::proportional(theme::FS_CAPTION),
        p.text3,
        theme::TRACK_SMALL,
    );
    let mut x = r.left() + 2.0;
    if let Some(open) = open {
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &label));
        let o = anim(ui, resp.id.with("open"), open);
        paint_chevron(ui.painter(), egui::pos2(x + 4.0, r.center().y), o, p.text3);
        x += 14.0;
        focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    }
    ui.painter()
        .galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.text3);
    open.is_some()
        && resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}
