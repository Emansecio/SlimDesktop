use super::*;

pub(super) const TABS: [SwarmTab; 4] = [
    SwarmTab::Board,
    SwarmTab::Agents,
    SwarmTab::Graph,
    SwarmTab::Summary,
];
pub(super) const SPEEDS: [(f32, &str); 4] = [(0.5, "0,5×"), (1.0, "1×"), (2.0, "2×"), (4.0, "4×")];
pub(super) const POST_SHOWN_MAX: usize = 4000;
pub(super) const ASK_SHOWN_MAX: usize = 400;
pub(super) const GUTTER_L: f32 = 34.0;
pub(super) const GUTTER_R: f32 = 50.0;
pub(super) const NEWS_H: f32 = 26.0;
pub(super) const FOLD_H: f32 = 30.0;
pub(super) const BODY: f32 = theme::FS_UI;
pub(super) const AGENT_PLATE: f32 = 30.0;
pub(super) const LIVE_DOT: f32 = 10.0;
pub(super) const QUEUE_SHOWN: usize = 3;
pub(super) const FLASH_S: f64 = 1.6;
pub(super) const ENTER_RISE: f32 = 6.0;
pub(super) const EDGE_PULSE_S: f64 = 0.7;
pub(super) const PULSE_S: f64 = 1.8;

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

pub(super) fn board_search_id() -> Id {
    Id::unique("swarm-busca")
}

pub(super) struct Replay {
    pub(super) i: usize,
    pub(super) playing: bool,
    pub(super) due: f64,
}

#[derive(Clone, PartialEq)]
pub(super) struct RowsKey {
    pub(super) swarm: String,
    pub(super) query: String,
    pub(super) agent: Option<String>,
    pub(super) pair: Option<String>,
    pub(super) channel: Option<String>,
    pub(super) width: u32,
    pub(super) news: u64,
    pub(super) compact: bool,
    pub(super) open_notes: Vec<u64>,
}

pub(super) struct Row {
    pub(super) idx: u32,
    pub(super) top: f32,
    pub(super) h: f32,
    pub(super) head: bool,
    pub(super) news: bool,
    pub(super) fold: u32,
    pub(super) end: u64,
    pub(super) measured: bool,
}

/// As linhas do Quadro já medidas. Um post novo só mede o que chegou; mudar a busca, o filtro ou
/// a largura mede tudo de novo.
#[derive(Default)]
pub(super) struct BoardRows {
    pub(super) key: Option<RowsKey>,
    pub(super) done: usize,
    pub(super) last: Option<usize>,
    pub(super) news_done: bool,
    pub(super) run: Option<u64>,
    pub(super) rows: Vec<Row>,
    pub(super) total: f32,
}

/// O que a pessoa pediu num quadro, aplicado depois do desenho.
pub(in crate::app) enum Act {
    Open(u64),
    Stop(u64),
    Ask(u64, bool),
    Model(String, String),
    Retry(String),
    Land(String),
    LandAnswer(String, bool),
    Remove(String),
    Filter(String),
    Jump(u64),
    Limits(u64, usize),
    Archive,
    FilterPair(String, String),
}

#[derive(Debug, PartialEq)]
pub(super) struct ChannelCount {
    pub(super) name: String,
    pub(super) posts: usize,
    pub(super) new: usize,
}

/// Conta posts e novos (a partir de `news`) por canal, na ordem do registro; o quadro aberto primeiro.
pub(super) fn channel_counts(
    entries: &[Line],
    channels: &[String],
    news: u64,
) -> Vec<ChannelCount> {
    let mut out: Vec<_> = std::iter::once(String::new())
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

pub(super) fn state_color(s: State, p: &Palette) -> Color32 {
    match s {
        State::NeedsYou | State::Paused => p.warning,
        State::Stuck | State::Failed => p.danger,
        State::Working => p.ink,
        State::Waiting | State::Removed => p.text3,
    }
}

#[inline]
pub(in crate::app) fn f_sm() -> FontId {
    FontId::proportional(theme::FS_SMALL)
}

#[inline]
pub(in crate::app) fn f_cap() -> FontId {
    FontId::proportional(theme::FS_CAPTION)
}

#[inline]
pub(in crate::app) fn lbl(
    ui: &mut Ui,
    t: impl Into<String>,
    sz: f32,
    c: Color32,
) -> egui::Response {
    ui.label(RichText::new(t).size(sz).color(c))
}

#[inline]
pub(in crate::app) fn lbl_m(
    ui: &mut Ui,
    t: impl Into<String>,
    sz: f32,
    c: Color32,
) -> egui::Response {
    ui.label(RichText::new(t).font(theme::medium(sz)).color(c))
}

#[inline]
pub(in crate::app) fn lbl_t(
    ui: &mut Ui,
    t: impl Into<String>,
    sz: f32,
    c: Color32,
) -> egui::Response {
    ui.add(Label::new(RichText::new(t).size(sz).color(c)).truncate())
}

#[inline]
pub(in crate::app) fn lbl_w(
    ui: &mut Ui,
    t: impl Into<String>,
    sz: f32,
    c: Color32,
) -> egui::Response {
    wrap_label(ui, &t.into(), FontId::proportional(sz), c, false)
}

#[inline]
pub(in crate::app) fn rtl<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(Layout::right_to_left(Align::Center), add)
        .inner
}

#[inline]
pub(in crate::app) fn ltr<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(Layout::left_to_right(Align::Center), add)
        .inner
}

#[inline]
pub(in crate::app) fn row_hover(
    ui: &Ui,
    pt: &Painter,
    r: Rect,
    resp: &egui::Response,
    rad: u8,
    p: &Palette,
) -> f32 {
    let h = hover_anim(ui, resp);
    if h > 0.0 {
        rect_fill(pt, r, rad, p.hover.gamma_multiply(h));
    }
    h
}

pub(super) fn scroll_v(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    bg: Color32,
    add: impl FnOnce(&mut Ui),
) {
    let out = ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - SCROLL_GUTTER);
            add(ui);
        });
    scroll_fades(ui, &out, bg);
}

pub(super) fn popup_menu(btn: &egui::Response, width: f32, add: impl FnOnce(&mut Ui)) {
    Popup::menu(btn)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(width);
            add(ui);
        });
}

pub(super) fn open_coord(acts: &mut Vec<Act>, e: &Engine) {
    acts.extend(
        e.roster
            .get(COORDINATOR)
            .map(|m| Act::Open(m.spec.session_id)),
    );
}

pub(super) fn menu_toggle(ui: &mut Ui, p: &Palette, title: &str, on: &mut bool) {
    if menu_choice(ui, p, title, "", *on) {
        *on = !*on;
    }
}

pub(super) fn menu_choice(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    trailing: &str,
    selected: bool,
) -> bool {
    MenuRow {
        title,
        trailing,
        selected,
        ..MenuRow::default()
    }
    .show(ui, p)
    .clicked()
}

pub(in crate::app) fn alloc_dot_pulse(
    ui: &mut Ui,
    box_sz: f32,
    r: f32,
    c: Color32,
    filled: bool,
    pulse: bool,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(box_sz), Sense::hover());
    let pt = ui.painter();
    if filled {
        pt.circle_filled(rect.center(), r, c);
    } else {
        pt.circle_stroke(rect.center(), r, Stroke::new(1.3, c));
    }
    if pulse {
        paint_live_pulse(ui, pt, rect.center(), r, c);
    }
}

/// Bolinha de estado: cheia para quem age agora, vazada para quem espera; `bg` separa do fundo.
pub(in crate::app) fn paint_state_dot(
    pt: &Painter,
    c: Pos2,
    r: f32,
    s: State,
    p: &Palette,
    bg: Color32,
) {
    pt.circle_filled(c, r + 1.5, bg);
    let color = state_color(s, p);
    match s {
        State::Working | State::NeedsYou | State::Stuck | State::Failed => {
            pt.circle_filled(c, r, color);
        }
        State::Waiting | State::Paused => {
            pt.circle_stroke(c, r - 0.6, Stroke::new(1.3, color));
        }
        State::Removed => {
            let dim = color.gamma_multiply(0.6);
            pt.circle_stroke(c, r - 0.6, Stroke::new(1.3, dim));
            pt.line_segment(
                [c - Vec2::splat(r * 0.5), c + Vec2::splat(r * 0.5)],
                Stroke::new(1.2, dim),
            );
        }
    }
}

pub(super) fn paint_state_dot_pulse(
    ui: &Ui,
    pt: &Painter,
    c: Pos2,
    r: f32,
    s: State,
    p: &Palette,
    bg: Color32,
) {
    paint_state_dot(pt, c, r, s, p, bg);
    if s == State::Working {
        paint_live_pulse(ui, pt, c, r, state_color(s, p));
    }
}

/// Placa do agente: inicial numa placa neutra e bolinha de estado opcional no canto.
pub(super) fn paint_plate(
    pt: &Painter,
    r: Rect,
    name: &str,
    p: &Palette,
    state: Option<State>,
    bg: Color32,
) {
    let ink = p.text2;
    rect_box(
        pt,
        r,
        (r.height() * 0.3) as u8,
        theme::raised_fill(p),
        Stroke::new(1.0, p.border),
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
    paint_text(
        pt,
        r.center(),
        Align2::CENTER_CENTER,
        &initial,
        theme::medium(fs),
        ink,
    );
    if let Some(s) = state {
        paint_state_dot(pt, r.right_bottom() - Vec2::splat(2.5), 3.6, s, p, bg);
    }
}

pub(super) fn live_stream_lines(
    ui: &mut Ui,
    headline: Option<&str>,
    preview: Option<&str>,
    is_code: bool,
    p: &Palette,
) {
    if let Some(head) = headline {
        lbl_t(ui, head, theme::FS_CAPTION, p.ink);
    }
    if let Some(prev) = preview {
        let font = if is_code {
            FontId::monospace(theme::MONO_SMALL)
        } else {
            f_cap()
        };
        ui.add(Label::new(RichText::new(prev).font(font).color(p.text3)).truncate());
    }
}

/// Botões de resposta a pedido pendente (`Permitir`/`Recusar`/`Abrir`/`Responder`).
pub(super) fn paint_ask_buttons(
    ui: &mut Ui,
    sid: u64,
    kind: AskKind,
    text: &str,
    rtl_order: bool,
    p: &Palette,
    acts: &mut Vec<Act>,
) {
    let whole = fits_whole(text);
    if kind != AskKind::Approval || (rtl_order && !whole) {
        let (lbl_s, tip) = if kind != AskKind::Approval {
            ("Responder", "Abre a conversa deste agente, com a pergunta")
        } else {
            (
                "Abrir a conversa",
                "O pedido é longo: leia inteiro antes de permitir",
            )
        };
        if btn_sm(ui, lbl_s, Kind::Primary, p)
            .on_hover_text(tip)
            .clicked()
        {
            acts.push(Act::Open(sid));
        }
        return;
    }
    let btns: &[(&str, Kind, Option<bool>)] = if rtl_order {
        &[
            ("Recusar", Kind::Secondary, Some(false)),
            ("Permitir", Kind::Primary, Some(true)),
        ]
    } else if whole {
        &[
            ("Permitir", Kind::Primary, Some(true)),
            ("Recusar", Kind::Secondary, Some(false)),
            ("Abrir a conversa", Kind::Ghost, None),
        ]
    } else {
        &[
            ("Recusar", Kind::Secondary, Some(false)),
            ("Abrir a conversa", Kind::Primary, None),
        ]
    };
    for &(label, k, allow) in btns {
        if btn_sm(ui, label, k, p).clicked() {
            acts.push(allow.map_or(Act::Open(sid), |ok| Act::Ask(sid, ok)));
        }
    }
}

/// O texto de um post: `@nome` e `#12` realçados, `código`, **negrito** e itens de lista ("- ").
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
    let plain = TextFormat {
        font_id: FontId::proportional(BODY),
        color,
        line_height: Some(BODY * line),
        ..Default::default()
    };
    let hot = TextFormat {
        color: p.accent,
        ..plain.clone()
    };
    let bold = TextFormat {
        font_id: theme::medium(BODY),
        ..plain.clone()
    };
    let code = TextFormat {
        font_id: FontId::monospace(theme::MONO),
        background: p.hover,
        ..plain.clone()
    };
    let mut chars = 0usize;
    let mut push = |job: &mut egui::text::LayoutJob, piece: &str, fmt: &TextFormat| {
        if !piece.is_empty() {
            chars += piece.chars().count();
            job.append(piece, 0.0, fmt.clone());
        }
        chars
    };
    let (b, mut refs, mut i, mut from) = (text.as_bytes(), Vec::new(), 0usize, 0usize);
    while i < b.len() {
        let c = b[i];
        let span = if (i == 0 || b[i - 1] == b'\n')
            && (c == b'-' || c == b'*')
            && b.get(i + 1) == Some(&b' ')
        {
            Some((i + 2, "• ", &plain))
        } else if c == b'`' {
            find_on_line(b, i + 1, b"`")
                .filter(|e| *e > i + 1)
                .map(|e| (e + 1, &text[i + 1..e], &code))
        } else if c == b'*' && b.get(i + 1) == Some(&b'*') {
            find_on_line(b, i + 2, b"**")
                .filter(|e| *e > i + 2)
                .map(|e| (e + 2, &text[i + 2..e], &bold))
        } else {
            None
        };
        if let Some((next, piece, fmt)) = span {
            push(&mut job, &text[from..i], &plain);
            push(&mut job, piece, fmt);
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

pub(super) fn find_on_line(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    b[from..]
        .split(|&ch| ch == b'\n')
        .next()
        .and_then(|l| l.windows(pat.len()).position(|w| w == pat))
        .map(|p| from + p)
}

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

/// Estimativa O(1) (sem layout de fonte) da altura do corpo de um post.
pub(super) fn estimate_body_height(text: &str, wrap: f32, line: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let chars_per_line = ((wrap.max(40.0) / (BODY * 0.44)).floor() as usize).max(1);
    let slice = crate::text_util::truncate_utf8(text, POST_SHOWN_MAX);
    let lines: usize = slice
        .split('\n')
        .map(|part| {
            (if part.is_ascii() {
                part.len()
            } else {
                part.chars().count()
            })
            .max(1)
            .div_ceil(chars_per_line)
        })
        .sum();
    lines.max(1) as f32 * (BODY * line)
}

impl BoardRows {
    /// Põe as linhas em dia com o quadro; estima a altura em O(1) por linha.
    pub(super) fn update(&mut self, entries: &[Line], narrators: &HashSet<String>, key: RowsKey) {
        if self.key.as_ref() != Some(&key) || entries.len() < self.done {
            *self = BoardRows {
                key: Some(key.clone()),
                ..BoardRows::default()
            };
        }
        let (wrap, d, searching, has_narrators) = (
            key.width as f32 - GUTTER_L - GUTTER_R,
            density(key.compact),
            !key.query.is_empty(),
            !narrators.is_empty(),
        );
        if entries.len().saturating_sub(self.done) > 16 {
            self.rows.reserve(entries.len() - self.done);
        }
        for (i, e) in entries.iter().enumerate().skip(self.done) {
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
            let run = self.run.filter(|_| note && !news && !searching);
            if let Some(first) = run
                && !key.open_notes.contains(&first)
                && let Some(last) = self.rows.last_mut()
            {
                let before = last.h;
                last.fold = last.fold.max(1) + 1;
                last.end = e.n;
                last.h = FOLD_H + d.gap + if last.news { NEWS_H } else { 0.0 };
                last.measured = true;
                self.total += last.h - before;
                self.last = Some(i);
                continue;
            }
            self.run = if note { run.or(Some(e.n)) } else { None };
            let head = news || view::starts_group(self.last.map(|k| &entries[k]), e);
            let shown =
                board_display_text(e, has_narrators && narrators.contains(&e.from), searching);
            let h = estimate_body_height(&shown, wrap, d.line)
                + d.gap
                + if news { NEWS_H } else { 0.0 }
                + if head { d.head } else { 0.0 };
            self.rows.push(Row {
                idx: i as u32,
                top: self.total,
                h,
                head,
                news,
                fold: 0,
                end: e.n,
                measured: false,
            });
            self.total += h;
            self.last = Some(i);
        }
        self.done = entries.len();
    }

    /// Mede com precisão (via `painter.layout_job`) as linhas ainda não medidas em `[start..end_excl)`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn measure_range(
        &mut self,
        pt: &Painter,
        entries: &[Line],
        narrators: &HashSet<String>,
        searching: bool,
        p: &Palette,
        wrap: f32,
        d: Density,
        start: usize,
        end_excl: usize,
    ) {
        let end = end_excl.min(self.rows.len());
        if start >= end {
            return;
        }
        let mut changed = false;
        for row in &mut self.rows[start..end] {
            if row.measured {
                continue;
            }
            let news_h = if row.news { NEWS_H } else { 0.0 };
            let e = &entries[row.idx as usize];
            let shown = board_display_text(
                e,
                !narrators.is_empty() && narrators.contains(&e.from),
                searching,
            );
            let body = pt
                .layout_job(post_job(&shown, p, p.ink, wrap, d.line).0)
                .size()
                .y;
            let exact_h = body + d.gap + news_h + if row.head { d.head } else { 0.0 };
            if (exact_h - row.h).abs() > 1e-4 {
                row.h = exact_h;
                changed = true;
            }
            row.measured = true;
        }
        if changed {
            let mut top = if start == 0 {
                0.0
            } else {
                self.rows[start - 1].top + self.rows[start - 1].h
            };
            for row in &mut self.rows[start..] {
                row.top = top;
                top += row.h;
            }
            self.total = top;
        }
    }
}

pub(super) fn diff_total(files: &[FileStat], total: usize) -> (u64, u64, String) {
    let sum =
        |f: fn(&FileStat) -> Option<u32>| files.iter().filter_map(f).map(u64::from).sum::<u64>();
    let more = if total > files.len() {
        " (contando só os primeiros)"
    } else {
        ""
    };
    (
        sum(|f| f.added),
        sum(|f| f.removed),
        format!("em {}{more}", plural(total, "arquivo", "arquivos")),
    )
}

pub(super) fn parse_limits(cap: &str, max: &str) -> Result<(u64, usize), String> {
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

/// Anel que cresce e some em volta do ponto de quem trabalha agora.
pub(in crate::app) fn paint_live_pulse(ui: &Ui, pt: &Painter, c: Pos2, r: f32, color: Color32) {
    if motion(ui.ctx(), 1.0) <= 0.0 {
        return;
    }
    let t = ((ui.input(|i| i.time) % PULSE_S) / PULSE_S) as f32;
    pt.circle_stroke(
        c,
        r * (1.0 + 1.6 * egui::emath::easing::cubic_out(t)),
        Stroke::new(1.2, color.gamma_multiply(0.55 * (1.0 - t))),
    );
    ui.ctx().request_repaint_after(anim_tick(ui.ctx()));
}

/// 0→1 (cubic-out) desde a primeira vez que `id` foi desenhado.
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

pub(super) fn paint_fold(
    ui: &mut Ui,
    pt: &Painter,
    r: Rect,
    n: u32,
    first: &str,
    id: Id,
    p: &Palette,
) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let label = format!("{n} avisos do app");
    ax_btn(&resp, &format!("{label}, recolhidos. Abrir"));
    row_hover(ui, pt, r, &resp, theme::RADIUS_S, p);
    let mid = r.center().y;
    let plate = Rect::from_center_size(pos2(r.left() + 12.0, mid), Vec2::splat(18.0));
    rect_fill(pt, plate, theme::RADIUS_S, p.hover);
    paint_icon(pt, plate.center(), "ⓘ", 12.0, p.text3);
    let g = pt.layout_no_wrap(label, theme::medium(theme::FS_SMALL), p.text2);
    let (x, w) = (r.left() + GUTTER_L, g.size().x);
    galley_mid_y(pt, x, mid, g, p.text2);
    let summary = format!("· {}", first.lines().next().unwrap_or(""));
    paint_elided(
        pt,
        pos2(x + w + 6.0, mid + 0.5),
        &summary,
        f_cap(),
        p.text3,
        r.right() - 24.0 - (x + w + 6.0),
    );
    paint_chevron(pt, pos2(r.right() - 10.0, mid), 0.0, p.text3);
    focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    hand(resp)
}

pub(in crate::app) fn tabular(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
) -> egui::text::LayoutJob {
    tabular_job(ui.painter(), text, &FontId::proportional(size), color).0
}

pub(super) fn sorted(set: &HashSet<u64>) -> Vec<u64> {
    let mut v: Vec<u64> = set.iter().copied().collect();
    v.sort_unstable();
    v
}

pub(super) fn dist_to_segment(q: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 {
        ((q - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (q - (a + ab * t)).length()
}

pub(super) fn fits_whole(text: &str) -> bool {
    text.len() <= ASK_SHOWN_MAX
}

pub(super) fn search_box(
    ui: &mut Ui,
    p: &Palette,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    let margin = Margin {
        left: 30,
        right: 8,
        top: 6,
        bottom: 6,
    };
    let out = egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
        .show(ui, |ui| {
            ui.set_width(width.max(80.0));
            ui.add(
                TextEdit::singleline(text)
                    .frame(egui::Frame::NONE.inner_margin(margin))
                    .desired_width(f32::INFINITY)
                    .font(f_sm())
                    .hint_text(RichText::new(hint).font(f_sm()).color(p.text3)),
            )
        });
    let r = out.response.rect;
    paint_icon(
        ui.painter(),
        pos2(r.left() + 16.0, r.center().y),
        "⌕",
        14.0,
        p.text3,
    );
    if out.inner.has_focus() {
        rect_box(
            ui.painter(),
            r,
            theme::ROW_RADIUS,
            Color32::TRANSPARENT,
            Stroke::new(1.0, p.border_strong),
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

pub(super) fn transport(
    ui: &mut Ui,
    p: &Palette,
    kind: Transport,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(theme::ICON_BUTTON), sense);
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    let h = anim(ui, resp.id.with("hover"), enabled && resp.hovered());
    let bg = if enabled && resp.is_pointer_button_down_on() {
        p.border
    } else {
        p.hover.gamma_multiply(h)
    };
    if bg.a() > 0 {
        rect_fill(ui.painter(), r, theme::BUTTON_RADIUS, bg);
    }
    let color = if enabled {
        p.text2.lerp_to_gamma(p.ink, h)
    } else {
        p.text3.gamma_multiply(0.5)
    };
    let (c, pt) = (r.center(), ui.painter());
    let tri = |cx: f32, right: bool| {
        let s = if right { 1.0 } else { -1.0 };
        pt.add(Shape::convex_polygon(
            vec![
                pos2(cx - 3.5 * s, c.y - 5.0),
                pos2(cx + 4.0 * s, c.y),
                pos2(cx - 3.5 * s, c.y + 5.0),
            ],
            color,
            Stroke::NONE,
        ));
    };
    let bar = |cx: f32| {
        pt.rect_filled(
            Rect::from_center_size(pos2(cx, c.y), Vec2::new(2.0, 10.0)),
            theme::RADIUS_XXS,
            color,
        );
    };
    match kind {
        Transport::Start => {
            bar(c.x - 5.0);
            tri(c.x + 1.5, false);
        }
        Transport::Prev => tri(c.x, false),
        Transport::Play => tri(c.x + 0.5, true),
        Transport::Pause => {
            bar(c.x - 3.0);
            bar(c.x + 3.0);
        }
        Transport::Next => tri(c.x, true),
    }
    focus_ring(ui, &resp, r, theme::BUTTON_RADIUS, p);
    resp.on_hover_text(tip)
}

pub(super) fn group_label(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    n: usize,
    open: Option<bool>,
) -> bool {
    let sense = if open.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), sense);
    let label = format!("{text} {n}");
    let g = tracked(ui.painter(), &label, f_cap(), p.text3, theme::TRACK_SMALL);
    let mut x = r.left() + 2.0;
    if let Some(open) = open {
        ax_sel(&resp, open, &label);
        paint_chevron(
            ui.painter(),
            pos2(x + 4.0, r.center().y),
            anim(ui, resp.id.with("open"), open),
            p.text3,
        );
        x += 14.0;
        focus_ring(ui, &resp, r, theme::RADIUS_S, p);
    }
    galley_mid_y(ui.painter(), x, r.center().y, g, p.text3);
    open.is_some() && hand(resp).clicked()
}
