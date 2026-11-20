//! Subagentes avulsos em tempo real no Slim Desktop:
//! - Exibição aninhada na sidebar sob a conversa pai (igual ao Antigravity)
//! - Visão focada ao vivo ao clicar num subagente (passos em tempo real, streaming, pausar/retomar,
//!   cancelar e envio de mensagem em modo `steer` imediato ou `queue` na fila)
//! - Faixa compacta acima do composer da conversa pai com controles diretos
//! - Comando `/subagents <tarefa>` para forçar paralelização sob demanda.

use super::*;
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
    /// Faixa acima do composer expandida/recolhida por sessão (`None` = aberta enquanto há ativos).
    pub strip_open: HashMap<u64, bool>,
    /// IDs de subagentes já finalizados dispensados da faixa acima do composer.
    pub dismissed: HashMap<u64, HashSet<String>>,
    /// Mini-campo de intervenção inline aberto na faixa: `(session_id, subagent_id)`.
    pub inline_steer_for: Option<(u64, String)>,
    /// Texto do campo de mensagem (usado tanto na visão focada quanto na intervenção inline).
    pub draft: String,
    /// Conversas cujo painel já abriu sozinho para os subagentes ativos de agora; sai quando
    /// todos terminam, para o próximo lote abrir de novo.
    pub panel_opened: HashSet<u64>,
}

fn subagent_status_style(status: SubagentStatus, p: &Palette) -> (Color32, &'static str) {
    match status {
        SubagentStatus::Queued => (p.text3, "Na fila"),
        SubagentStatus::Running => (p.accent, "Rodando"),
        SubagentStatus::Paused => (p.warning, "Pausado"),
        SubagentStatus::Completed => (p.success, "Concluído"),
        SubagentStatus::Cancelled => (p.text3, "Cancelado"),
        SubagentStatus::Failed => (p.danger, "Falhou"),
    }
}

fn paint_subagent_status_icon(ui: &mut Ui, c: egui::Pos2, status: SubagentStatus, p: &Palette, reduce: bool) {
    if status == SubagentStatus::Running && !reduce {
        spinner(ui, c, 4.2, p.accent);
        return;
    }
    let painter = ui.painter().clone();
    paint_status_glyph(ui, &painter, c, status, subagent_status_style(status, p).0, false);
}

/// O desenho de cada estado na cor dada (para esmaecer na troca de estado). `pulse` põe o anel
/// "ao vivo" em volta do ponto de quem roda (some sozinho com "Reduzir animações").
fn paint_status_glyph(ui: &Ui, painter: &egui::Painter, c: egui::Pos2, status: SubagentStatus, color: Color32, pulse: bool) {
    match status {
        SubagentStatus::Running => {
            painter.circle_filled(c, 3.2, color);
            if pulse {
                swarm_panel::paint_live_pulse(ui, painter, c, 3.2, color);
            }
        }
        SubagentStatus::Queued => {
            painter.circle_stroke(c, 3.2, Stroke::new(1.2, color));
        }
        SubagentStatus::Paused => paint_pause_bars(painter, c, 4.0, color),
        SubagentStatus::Completed => paint_icon(painter, c, "ok", 12.0, color),
        SubagentStatus::Cancelled => paint_icon(painter, c, "✕", 10.5, color),
        SubagentStatus::Failed => paint_icon(painter, c, "fail", 12.0, color),
    }
}

/// Duas barrinhas verticais de pausa, `h` de meia altura.
fn paint_pause_bars(painter: &egui::Painter, c: egui::Pos2, h: f32, color: Color32) {
    for dx in [-1.8, 1.8] {
        painter.line_segment([egui::pos2(c.x + dx, c.y - h), egui::pos2(c.x + dx, c.y + h)], Stroke::new(1.5, color));
    }
}

/// Linha do subagente na aba do painel direito: compacta quando terminou, com a atividade ao
/// vivo embaixo enquanto trabalha.
const SUB_ROW_H: f32 = 26.0;
const SUB_ROW_LIVE_H: f32 = 42.0;
/// Centro do ícone de estado e começo da coluna de texto (nome e atividade alinhados nela),
/// com folga para o anel do pulso não encostar no nome.
const SUB_ICON_X: f32 = 12.0;
const SUB_TEXT_X: f32 = 27.0;
/// Botões rápidos (pausar/retomar, cancelar) que aparecem ao passar o mouse.
const SUB_ACT_BTN: f32 = 20.0;
/// Depois de terminar, o ✓ fica verde por este tempo (s) e então assenta no neutro em `SUB_SETTLE_S`.
const SUB_HOLD_S: f32 = 0.5;
const SUB_SETTLE_S: f32 = 1.2;
/// O halo verde em volta do ✓ logo que o subagente termina.
const SUB_GLOW_S: f32 = 0.7;

/// O que o subagente está fazendo agora, em uma frase curta para a sidebar ("Lendo src/auth.rs",
/// "Rodando cargo test", "Pensando…", "Pausado"). `None` quando ele já terminou. As mensagens na
/// fila vão à parte (`queue_note`), para o corte de uma frase longa não escondê-las.
pub(super) fn subagent_now_line(sub: &SubagentInfo) -> Option<String> {
    Some(match sub.status {
        s if s.is_terminal() => return None,
        SubagentStatus::Paused => "Pausado".to_string(),
        SubagentStatus::Queued => "Aguardando vaga".to_string(),
        _ => match sub.steps.iter().rev().find(|s| s.running) {
            // O passo em andamento diz mais (e oscila menos) que a última linha de saída dele.
            Some(step) => {
                let done = tool_icon(&step.name).1;
                let verb = running_verb(&done);
                let target = step.target.lines().next().unwrap_or("").trim();
                if target.is_empty() { verb.to_string() } else { format!("{verb} {target}") }
            }
            None => match sub.activity.lines().map(str::trim).find(|l| !l.is_empty()) {
                Some(line) => line.to_string(),
                None => "Trabalhando…".to_string(),
            },
        },
    })
}

/// "2 na fila" enquanto há mensagens esperando um subagente ativo.
fn queue_note(sub: &SubagentInfo) -> Option<String> {
    (sub.status.is_active() && sub.queued_messages > 0).then(|| format!("{} na fila", sub.queued_messages))
}

/// Duração curta para a ponta direita da linha ("12 s", "3 min", "2 h"); a exata vai na dica.
fn compact_secs(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h", s / 3600),
    }
}

/// O que vai à direita do papel: o tempo enquanto roda; ao terminar, a duração ou, sem ela, os passos.
fn subagent_meta(sub: &SubagentInfo) -> String {
    if sub.status.is_active() || sub.elapsed_ms >= 1000 {
        compact_secs(sub.elapsed_ms / 1000)
    } else {
        plural(sub.steps.len(), "passo", "passos")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct GroupCounts {
    total: usize,
    running: usize,
    queued: usize,
    paused: usize,
    failed: usize,
}

fn group_counts(list: &[SubagentInfo]) -> GroupCounts {
    let mut c = GroupCounts { total: list.len(), ..GroupCounts::default() };
    for s in list {
        match s.status {
            SubagentStatus::Running => c.running += 1,
            SubagentStatus::Queued => c.queued += 1,
            SubagentStatus::Paused => c.paused += 1,
            SubagentStatus::Failed => c.failed += 1,
            SubagentStatus::Completed | SubagentStatus::Cancelled => {}
        }
    }
    c
}

/// Resumo do grupo para o topo da aba: "3 subagentes · 1 rodando · 1 pausado".
fn group_summary(c: &GroupCounts) -> String {
    let mut parts = vec![plural(c.total, "subagente", "subagentes")];
    if c.running > 0 {
        parts.push(format!("{} rodando", c.running));
    }
    if c.queued > 0 {
        parts.push(format!("{} na fila", c.queued));
    }
    if c.paused > 0 {
        parts.push(plural(c.paused, "pausado", "pausados"));
    }
    if c.failed > 0 {
        parts.push(format!("{} {}", c.failed, if c.failed == 1 { "falhou" } else { "falharam" }));
    }
    parts.join(" · ")
}

/// Estado anterior e há quanto tempo (s) o subagente passou ao estado atual. Na primeira vez
/// que aparece não há transição: quem abre o app não vê o ✓ de algo que acabou há horas.
fn status_transition(ctx: &egui::Context, id: Id, cur: SubagentStatus) -> (SubagentStatus, f32) {
    let now = ctx.input(|i| i.time);
    match ctx.data(|d| d.get_temp::<(SubagentStatus, SubagentStatus, f64)>(id)) {
        Some((from, to, since)) if to == cur => (from, (now - since) as f32),
        Some((_, to, _)) => {
            ctx.data_mut(|d| d.insert_temp(id, (to, cur, now)));
            (to, 0.0)
        }
        None => {
            ctx.data_mut(|d| d.insert_temp(id, (cur, cur, f64::NEG_INFINITY)));
            (cur, f32::INFINITY)
        }
    }
}

/// A cor do estado; o ✓ começa verde e vai ao neutro conforme `settle` vai de 0 a 1.
fn subagent_tone(status: SubagentStatus, settle: f32, p: &Palette) -> Color32 {
    match status {
        SubagentStatus::Completed => p.success.lerp_to_gamma(p.text3, settle),
        _ => subagent_status_style(status, p).0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubAct {
    Pause,
    Resume,
    Cancel,
}

/// Mini botão de ação da linha. Só recebe clique quando `live` (linha com o mouse ou o foco);
/// fora disso apenas esmaece junto com `alpha`.
#[allow(clippy::too_many_arguments)]
fn sub_action_button(ui: &mut Ui, painter: &egui::Painter, rect: egui::Rect, id: Id, act: SubAct, alpha: f32, live: bool, p: &Palette) -> bool {
    let tip = match act {
        SubAct::Pause => "Pausar: congela antes do próximo passo, sem gastar tokens",
        SubAct::Resume => "Retomar",
        SubAct::Cancel => "Cancelar este subagente",
    };
    let resp = live.then(|| ui.interact(rect, id, Sense::click()));
    let h = anim(ui, id.with("hover"), resp.as_ref().is_some_and(|r| r.hovered()));
    if h > 0.0 {
        painter.rect_filled(rect, CornerRadius::same(theme::RADIUS_S), p.border.gamma_multiply(h * alpha));
    }
    let hot = if act == SubAct::Cancel { p.danger } else { p.ink };
    let color = p.text2.lerp_to_gamma(hot, h).gamma_multiply(alpha);
    let c = rect.center();
    match act {
        SubAct::Pause => paint_pause_bars(painter, c, 3.5, color),
        SubAct::Resume => {
            let pts = vec![c + Vec2::new(-2.5, -4.0), c + Vec2::new(4.0, 0.0), c + Vec2::new(-2.5, 4.0)];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        SubAct::Cancel => paint_icon(painter, c, "✕", 10.5, color),
    }
    let Some(resp) = resp else { return false };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    focus_ring(ui, &resp, rect, theme::RADIUS_S, p);
    resp.on_hover_text(tip).clicked()
}

/// O clique numa linha de subagente: abrir, ou uma das ações rápidas.
struct SubRowOut {
    open: bool,
    act: Option<SubAct>,
}

/// Uma linha de subagente. Nasce crescendo, troca de altura suavemente entre o formato ao vivo
/// (2 linhas) e o compacto, e esmaece o ícone de um estado para o outro.
fn sub_row(ui: &mut Ui, sid: u64, sub: &SubagentInfo, selected: bool, p: &Palette) -> SubRowOut {
    let key = Id::unique(("sub-row", sid, sub.id.as_str()));
    let reduce = motion(ui.ctx(), 1.0) <= 0.0;
    let born = swarm_panel::appear(ui, key.with("born"), theme::MOTION_PAGE);
    let line = subagent_now_line(sub);
    // A frase some junto com a altura quando o subagente termina, em vez de sumir de uma vez.
    let shown_line = match &line {
        Some(l) => {
            ui.data_mut(|d| d.insert_temp(key.with("line"), l.clone()));
            Some(l.clone())
        }
        None => ui.data(|d| d.get_temp::<String>(key.with("line"))),
    };
    let full_h = ease_to(ui.ctx(), key.with("h"), if line.is_some() { SUB_ROW_LIVE_H } else { SUB_ROW_H }, theme::MOTION_PAGE);
    let width = ui.available_width();
    let (alloc, _) = ui.allocate_exact_size(Vec2::new(width, full_h * born), Sense::hover());
    let resp = ui.interact(alloc, key, Sense::click());
    let row = egui::Rect::from_min_size(alloc.min, Vec2::new(width, full_h));
    let mut painter = ui.painter_at(alloc);
    if born < 1.0 {
        painter.multiply_opacity(born);
    }
    let pill = row;
    let live = sub.status.is_active();
    let act_ids = [key.with("act-0"), key.with("act-1")];
    let act_focus = ui.memory(|m| act_ids.iter().any(|id| m.has_focus(*id)));
    let hot = ui.rect_contains_pointer(alloc) || resp.has_focus() || act_focus;
    let h = anim(ui, key.with("hover"), hot);
    let sel_t = anim(ui, key.with("sel"), selected);
    if sel_t > 0.0 {
        painter.rect_filled(pill, CornerRadius::same(theme::ROW_RADIUS), p.highlight.gamma_multiply(sel_t));
    }
    if h * (1.0 - sel_t) > 0.0 {
        painter.rect_filled(pill, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h * (1.0 - sel_t)));
    }

    // Ícone do estado: esmaece do anterior para o atual; ao concluir, brilha verde e assenta.
    let y1 = row.top() + SUB_ROW_H / 2.0;
    let icon_c = egui::pos2(pill.left() + SUB_ICON_X, y1);
    let (from, age) = status_transition(ui.ctx(), key.with("status"), sub.status);
    let blend = if reduce { 1.0 } else { egui::emath::easing::cubic_out((age / theme::MOTION_PAGE).clamp(0.0, 1.0)) };
    let just_done = from.is_active() && sub.status == SubagentStatus::Completed && !reduce;
    let settle = if just_done { egui::emath::easing::cubic_in_out(((age - SUB_HOLD_S) / SUB_SETTLE_S).clamp(0.0, 1.0)) } else { 1.0 };
    if blend < 1.0 || settle < 1.0 {
        ui.ctx().request_repaint();
    }
    if just_done && age < SUB_GLOW_S {
        let g = 1.0 - age / SUB_GLOW_S;
        painter.circle_filled(icon_c, 6.0 + 3.0 * (1.0 - g), p.success.gamma_multiply(0.22 * g));
    }
    if blend < 1.0 && from != sub.status {
        paint_status_glyph(ui, &painter, icon_c, from, subagent_tone(from, 1.0, p).gamma_multiply(1.0 - blend), false);
    }
    paint_status_glyph(ui, &painter, icon_c, sub.status, subagent_tone(sub.status, settle, p).gamma_multiply(blend), true);

    // À direita: o tempo; com o mouse (ou o foco) nas ativas, dá lugar a pausar/retomar e cancelar.
    let act_t = anim(ui, key.with("act"), hot && live);
    let cancel_r = egui::Rect::from_center_size(egui::pos2(pill.right() - 4.0 - SUB_ACT_BTN / 2.0, y1), Vec2::splat(SUB_ACT_BTN));
    let toggle_r = cancel_r.translate(Vec2::new(-(SUB_ACT_BTN + 2.0), 0.0));
    let meta_g = painter.layout_no_wrap(subagent_meta(sub), FontId::proportional(theme::FS_CAPTION), Color32::PLACEHOLDER);
    let meta_x = pill.right() - 8.0 - meta_g.size().x;
    if act_t < 1.0 {
        painter.galley(egui::pos2(meta_x, y1 - meta_g.size().y / 2.0), meta_g, p.text3.gamma_multiply(1.0 - act_t));
    }
    let mut act = None;
    if act_t > 0.0 && live {
        let first = if sub.status == SubagentStatus::Paused { SubAct::Resume } else { SubAct::Pause };
        if sub_action_button(ui, &painter, toggle_r, act_ids[0], first, act_t, hot, p) {
            act = Some(first);
        }
        if sub_action_button(ui, &painter, cancel_r, act_ids[1], SubAct::Cancel, act_t, hot, p) {
            act = Some(SubAct::Cancel);
        }
    }
    let right = meta_x + (toggle_r.left() - meta_x).min(0.0) * act_t;

    // Hierarquia: o nome de quem trabalha em tinta cheia e peso médio; a atividade e os números
    // um degrau abaixo (cinza, menor). Quem terminou recua para o tom secundário, peso normal.
    let title_x = pill.left() + SUB_TEXT_X;
    let (title_font, title_c) = if live || selected {
        (theme::medium(theme::FS_SMALL), p.ink)
    } else {
        (FontId::proportional(theme::FS_SMALL), p.text2.lerp_to_gamma(p.ink, h))
    };
    paint_elided(&painter, egui::pos2(title_x, y1), &sub.role, title_font, title_c, (right - title_x - 6.0).max(0.0));

    // Segunda linha: o que ele faz agora. Aparece e some junto com a altura extra da linha.
    let a2 = ((full_h - SUB_ROW_H) / (SUB_ROW_LIVE_H - SUB_ROW_H)).clamp(0.0, 1.0);
    if a2 > 0.0
        && let Some(text) = &shown_line
    {
        let y2 = row.top() + SUB_ROW_H + 4.0;
        let font = FontId::proportional(theme::FS_CAPTION);
        let mut right2 = pill.right() - 8.0;
        if let Some(q) = queue_note(sub) {
            let g = painter.layout_no_wrap(q, font.clone(), Color32::PLACEHOLDER);
            right2 -= g.size().x;
            painter.galley(egui::pos2(right2, y2 - g.size().y / 2.0), g, p.text3.gamma_multiply(a2));
            right2 -= 8.0;
        }
        let paused_t = anim(ui, key.with("paused"), sub.status == SubagentStatus::Paused);
        let c = p.text3.lerp_to_gamma(p.warning, 0.75 * paused_t).gamma_multiply(a2);
        paint_elided(&painter, egui::pos2(title_x, y2), text, font, c, (right2 - title_x).max(0.0));
    }

    let (_, status_lbl) = subagent_status_style(sub.status, p);
    let queue = queue_note(sub).map(|q| format!(" · {q}")).unwrap_or_default();
    let spoken = match &line {
        Some(l) => format!("Subagente {}, {}: {l}{queue}", sub.role, status_lbl.to_lowercase()),
        None => format!("Subagente {}, {}", sub.role, status_lbl.to_lowercase()),
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &spoken));
    focus_ring(ui, &resp, pill, theme::ROW_RADIUS, p);
    let activity = sub.activity.trim();
    let now = line.as_deref().filter(|l| !l.is_empty()).unwrap_or(activity);
    let tip = format!(
        "{}\n{status_lbl}{}{queue}{}\n{} · {}\nClique para acompanhar e controlar em tempo real",
        sub.role,
        if now.is_empty() || now == status_lbl { String::new() } else { format!(": {now}") },
        if !activity.is_empty() && activity != now && live { format!("\n{activity}") } else { String::new() },
        plural(sub.steps.len(), "passo", "passos"),
        fmt_secs(sub.elapsed_ms / 1000),
    );
    let open = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() && act.is_none();
    SubRowOut { open, act }
}

impl App {
    /// Snapshot em tempo real dos subagentes avulsos pertencentes à sessão `sid`.
    pub(super) fn session_subagents(&self, sid: u64) -> Vec<SubagentInfo> {
        let Some(s) = self.store.session(sid) else {
            return Vec::new();
        };
        let Some(cwd) = self.run_cwd(s) else {
            return Vec::new();
        };
        let agent_sid = s.agent_session.as_deref().unwrap_or("");
        crate::slim::subagents_snapshot(&cwd, agent_sid)
    }

    fn subagent_session_target(&self, sid: u64) -> Option<(PathBuf, String)> {
        let s = self.store.session(sid)?;
        let cwd = self.run_cwd(s)?;
        Some((cwd, s.agent_session.clone().unwrap_or_default()))
    }

    /// Dispensa subagentes já finalizados da faixa acima do composer ao iniciar um novo turno.
    pub(super) fn dismiss_finished_subagents(&mut self, sid: u64) {
        let list = self.session_subagents(sid);
        if list.is_empty() {
            return;
        }
        let set = self.subagent_ui.dismissed.entry(sid).or_default();
        for s in list {
            if s.status.is_terminal() {
                set.insert(s.id);
            }
        }
    }

    /// Aba "Subagentes" do painel direito: os subagentes da conversa aberta, um por linha, com o
    /// que cada um faz agora, ações rápidas no hover e clique para acompanhar na área principal.
    pub(super) fn subagents_tab(&mut self, ui: &mut Ui) {
        let Some(sid) = self.store.selected_session else { return };
        let list = self.session_subagents(sid);
        let p = self.palette;
        if list.is_empty() {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Nenhum subagente nesta conversa. Eles aparecem aqui quando o agente divide o trabalho, ou com /subagents seguido da tarefa.")
                        .size(theme::FS_SMALL)
                        .color(p.text3),
                )
                .wrap(),
            );
            return;
        }
        let selected_sub = self.subagent_ui.focus.as_ref().filter(|(s, _)| *s == sid).map(|(_, id)| id.clone());
        // O resumo começa na coluna do texto das linhas, não na borda do painel.
        ui.horizontal(|ui| {
            ui.add_space(SUB_TEXT_X);
            ui.label(RichText::new(group_summary(&group_counts(&list))).size(theme::FS_CAPTION).color(p.text3));
        });
        ui.add_space(4.0);
        let mut open_id: Option<String> = None;
        let mut action: Option<(String, SubAct)> = None;
        egui::ScrollArea::vertical().id_salt(("subagents-tab", sid)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for sub in &list {
                let out = sub_row(ui, sid, sub, selected_sub.as_deref() == Some(sub.id.as_str()), &p);
                if out.open {
                    open_id = Some(sub.id.clone());
                }
                if let Some(a) = out.act {
                    action = Some((sub.id.clone(), a));
                }
            }
        });
        if let Some(sub_id) = open_id {
            self.subagent_ui.focus = Some((sid, sub_id));
            self.subagent_ui.draft.clear();
        }
        if let Some((id, act)) = action
            && let Some((cwd, agent_sid)) = self.subagent_session_target(sid)
        {
            let sent = match act {
                SubAct::Pause => crate::slim::subagent_pause(&cwd, &agent_sid, &id),
                SubAct::Resume => crate::slim::subagent_resume(&cwd, &agent_sid, &id),
                SubAct::Cancel => crate::slim::subagent_cancel(&cwd, &agent_sid, &id),
            };
            if !sent {
                self.toast("Não consegui falar com o subagente: o motor desta conversa não está rodando.");
            }
        }
    }

    /// Quando subagentes começam na conversa aberta e o painel direito está fechado, ele abre na
    /// aba "Subagentes". Uma vez por lote: fechando o painel, ele não volta até todos terminarem.
    /// Painel já aberto em outra aba fica como está (a aba nova aparece com a contagem).
    pub(super) fn auto_open_subagents_panel(&mut self) {
        let Some(sid) = self.store.selected_session else { return };
        let active = self.session_subagents(sid).iter().any(|s| s.status.is_active());
        if !active {
            self.subagent_ui.panel_opened.remove(&sid);
            return;
        }
        if !self.subagent_ui.panel_opened.insert(sid) || self.swarm_panel_shown() {
            return;
        }
        if !self.store.settings.show_workspace {
            self.store.settings.show_workspace = true;
            self.ws.tab = Some(WsTab::Subagents);
            self.mark_dirty();
        }
    }

    /// Só para a foto de conferência (`SLIM_DESKTOP_SHOT_VIEW=subagents[-selected]`):
    /// cinco subagentes de exemplo na conversa aberta, um em cada estado.
    pub fn demo_subagents(&mut self, view: &str) {
        let Some(sid) = self.store.selected_session else { return };
        let Some(cwd) = self.store.session(sid).and_then(|s| self.run_cwd(s)) else { return };
        const DEMO_ID: &str = "demo-subagentes";
        if let Some(s) = self.store.session_mut(sid) {
            s.agent_session = Some(DEMO_ID.into());
        }
        let step = |name: &str, target: &str, running: bool| crate::slim::SubagentStep {
            id: format!("{name}-{target}"),
            name: name.into(),
            target: target.into(),
            running,
            is_error: false,
            duration_ms: if running { 0 } else { 900 },
            preview: String::new(),
        };
        let sub = |id: &str, role: &str, status: SubagentStatus, activity: &str, steps: Vec<crate::slim::SubagentStep>, secs: u64, queued: usize| SubagentInfo {
            id: id.into(),
            role: role.into(),
            prompt_summary: String::new(),
            mode: slim_core::OperatingMode::Auto,
            status,
            activity: activity.into(),
            steps,
            live_text: String::new(),
            result: None,
            error: None,
            elapsed_ms: secs * 1000,
            input_tokens: 0,
            output_tokens: 0,
            pending_steers: 0,
            queued_messages: queued,
        };
        let list = vec![
            sub("a", "Auditar autenticação", SubagentStatus::Running, "read · src/auth.rs", vec![step("grep", "token", false), step("read", "src/auth.rs", true)], 38, 0),
            sub("b", "Testes de integração", SubagentStatus::Running, "bash · cargo test", vec![step("bash", "cargo test --bin slim-desktop", true)], 75, 2),
            sub("c", "Revisar cobrança", SubagentStatus::Paused, "Pausado", vec![step("read", "billing.rs", false)], 21, 0),
            sub("d", "Mapear rotas da API", SubagentStatus::Completed, "Concluído", (0..9).map(|k| step("read", &format!("r{k}.rs"), false)).collect(), 42, 0),
            sub("e", "Lint do workspace", SubagentStatus::Failed, "Falhou", vec![step("bash", "cargo clippy", false)], 0, 0),
        ];
        crate::slim::demo_live_subagents(&cwd, DEMO_ID, list);
        if view == "subagents-selected" {
            self.subagent_ui.focus = Some((sid, "b".into()));
        }
    }

    /// Faixa ao vivo acima do composer da conversa pai: acompanha e controla todos os subagentes
    /// em paralelo (`Pausar`/`Retomar`, `Intervir` com `steer`/`fila`, `Cancelar` e `Abrir`).
    pub(super) fn subagents_strip(&mut self, ui: &mut Ui, sid: u64) {
        let all = self.session_subagents(sid);
        if all.is_empty() {
            return;
        }
        let dismissed = self.subagent_ui.dismissed.get(&sid);
        let visible: Vec<SubagentInfo> = all
            .into_iter()
            .filter(|s| s.status.is_active() || !dismissed.is_some_and(|set| set.contains(&s.id)))
            .collect();
        if visible.is_empty() {
            return;
        }
        let p = self.palette;
        let reduce = self.store.settings.reduce_motion;
        let running_n = visible.iter().filter(|s| matches!(s.status, SubagentStatus::Running | SubagentStatus::Queued)).count();
        let paused_n = visible.iter().filter(|s| s.status == SubagentStatus::Paused).count();
        let active_n = running_n + paused_n;
        let open = self.subagent_ui.strip_open.get(&sid).copied().unwrap_or(active_n > 0);

        let mut toggle_strip = false;
        let mut dismiss_done = false;
        let mut open_detail: Option<String> = None;
        let mut pause_id: Option<String> = None;
        let mut resume_id: Option<String> = None;
        let mut cancel_id: Option<String> = None;
        let mut toggle_inline_steer: Option<String> = None;
        let mut send_inline: Option<(String, String, bool)> = None;

        if active_n == 0 && !open {
            // Todos terminaram e a faixa está fechada: pílula discreta dispensável em 1 clique.
            let failed_n = visible.iter().filter(|s| s.status == SubagentStatus::Failed).count();
            let label = if failed_n > 0 {
                format!("{} · {}", plural(visible.len(), "subagente concluído", "subagentes concluídos"), plural(failed_n, "falhou", "falharam"))
            } else {
                plural(visible.len(), "subagente concluído", "subagentes concluídos")
            };
            ui.horizontal(|ui| {
                let pill_fill = if p.dark { p.surface.gamma_multiply(0.75) } else { p.surface };
                let pill_stroke = if failed_n > 0 { p.danger.gamma_multiply(0.35) } else { p.border.gamma_multiply(0.85) };
                egui::Frame::new()
                    .fill(pill_fill)
                    .stroke(Stroke::new(1.0, pill_stroke))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin { left: 9, right: 5, top: 3, bottom: 3 })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let galley = ui.painter().layout_no_wrap(label.clone(), FontId::proportional(theme::FS_CAPTION), p.text3);
                            let hit_w = 14.0 + 6.0 + galley.size().x + 6.0 + 10.0;
                            let (hr, hresp) = ui.allocate_exact_size(Vec2::new(hit_w, 18.0), Sense::click());
                            let hh = anim(ui, hresp.id.with("hover"), hresp.hovered());
                            paint_icon(ui.painter(), egui::pos2(hr.left() + 7.0, hr.center().y), "◇", 12.0, if failed_n > 0 { p.danger } else { p.text3.lerp_to_gamma(p.text2, hh) });
                            ui.painter().galley(egui::pos2(hr.left() + 20.0, hr.center().y - galley.size().y / 2.0), galley, p.text3.lerp_to_gamma(p.ink, hh));
                            paint_chevron(ui.painter(), egui::pos2(hr.right() - 5.0, hr.center().y), 0.0, p.text3.lerp_to_gamma(p.ink, hh));
                            if hresp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Expandir subagentes deste turno").clicked() {
                                toggle_strip = true;
                            }
                            let (xr, xresp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                            let xh = anim(ui, xresp.id.with("hover"), xresp.hovered());
                            if xh > 0.0 {
                                ui.painter().rect_filled(xr, CornerRadius::same(9), p.hover.gamma_multiply(xh));
                            }
                            paint_icon(ui.painter(), xr.center(), "✕", 10.5, p.text3.lerp_to_gamma(p.ink, xh));
                            if xresp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Limpar subagentes concluídos").clicked() {
                                dismiss_done = true;
                            }
                        });
                    });
            });
        } else {
            let title = if running_n > 0 && paused_n > 0 {
                format!("{} rodando · {}", plural(running_n, "subagente", "subagentes"), plural(paused_n, "pausado", "pausados"))
            } else if running_n > 0 {
                format!("{} trabalhando em paralelo", plural(running_n, "subagente", "subagentes"))
            } else if paused_n > 0 {
                format!("{} em pausa", plural(paused_n, "subagente", "subagentes"))
            } else {
                format!("Subagentes ({})", visible.len())
            };
            egui::Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .inner_margin(Margin { left: 6, right: 6, top: 4, bottom: 4 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
                    let ho = anim(ui, Id::unique(("subagents-open", sid)), open);
                    let clear_w = if active_n == 0 { 54.0 } else { 0.0 };
                    let click_rect = egui::Rect::from_min_max(hr.min, egui::pos2(hr.right() - clear_w, hr.bottom()));
                    let click_resp = ui.interact(click_rect, hresp.id.with("toggle"), Sense::click());
                    let hh = anim(ui, click_resp.id.with("hover"), click_resp.hovered());
                    if hh > 0.0 {
                        ui.painter().rect_filled(click_rect, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(hh));
                    }
                    let icon_c = egui::pos2(hr.left() + 13.0, hr.center().y);
                    if running_n > 0 && !reduce {
                        spinner(ui, icon_c, 4.0, p.accent);
                    } else {
                        paint_icon(ui.painter(), icon_c, "◇", 13.0, if active_n > 0 { p.accent } else { p.text3 });
                    }
                    let chev_x = if active_n == 0 { hr.right() - clear_w - 10.0 } else { hr.right() - 12.0 };
                    paint_chevron(ui.painter(), egui::pos2(chev_x, hr.center().y), ho, p.text3.lerp_to_gamma(p.ink, hh));
                    paint_elided(ui.painter(), egui::pos2(hr.left() + 26.0, hr.center().y), &title, theme::medium(theme::FS_SMALL), (if active_n > 0 { p.text2 } else { p.text3 }).lerp_to_gamma(p.ink, hh), (chev_x - hr.left() - 36.0).max(0.0));
                    if active_n == 0 {
                        let clear_rect = egui::Rect::from_min_max(egui::pos2(hr.right() - clear_w, hr.top()), hr.max);
                        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(clear_rect).layout(Layout::right_to_left(Align::Center)));
                        if text_link(&mut bar, "Limpar", theme::FS_CAPTION, &p).clicked() {
                            dismiss_done = true;
                        }
                    }
                    if click_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        toggle_strip = true;
                    }

                    if ho > 0.01 {
                        ui.scope(|ui| {
                            ui.multiply_opacity(ho);
                            for sub in &visible {
                                let (r, row_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
                                let h = anim(ui, row_resp.id.with(("sub-row", &sub.id)), ui.rect_contains_pointer(r));
                                if h > 0.0 {
                                    ui.painter().rect_filled(r, CornerRadius::same(theme::ROW_RADIUS), p.hover.gamma_multiply(h));
                                }
                                let right_edge;
                                {
                                    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(4.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
                                    bar.spacing_mut().item_spacing.x = 3.0;
                                    if sub.status.is_active() {
                                        if Btn::new("Cancelar", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Cancela apenas este subagente").clicked() {
                                            cancel_id = Some(sub.id.clone());
                                        }
                                        if Btn::new("Intervir", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Enviar mensagem imediata (steer) ou na fila sem precisar pausar").clicked() {
                                            toggle_inline_steer = Some(sub.id.clone());
                                        }
                                        if sub.status == SubagentStatus::Paused {
                                            if Btn::new("Retomar", Kind::Secondary).small().show(&mut bar, &p).clicked() {
                                                resume_id = Some(sub.id.clone());
                                            }
                                        } else if Btn::new("Pausar", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Congela antes do próximo passo sem gastar tokens").clicked() {
                                            pause_id = Some(sub.id.clone());
                                        }
                                    }
                                    if Btn::new("Abrir", Kind::Ghost).small().show(&mut bar, &p).on_hover_text("Ver atividade completa deste subagente em tempo real").clicked() {
                                        open_detail = Some(sub.id.clone());
                                    }
                                    bar.add_space(4.0);
                                    let meta = format!("{}p · {}", sub.steps.len(), fmt_secs(sub.elapsed_ms / 1000));
                                    let mr = bar.add(egui::Label::new(RichText::new(meta).size(theme::FS_CAPTION).color(p.text3)).extend());
                                    right_edge = mr.rect.left() - 8.0;
                                }
                                let icon_c = egui::pos2(r.left() + 12.0, r.center().y);
                                paint_subagent_status_icon(ui, icon_c, sub.status, &p, reduce);
                                let left_x = r.left() + 24.0;
                                let avail = (right_edge - left_x).max(0.0);
                                let role_r = paint_elided(ui.painter(), egui::pos2(left_x, r.center().y), &sub.role, theme::medium(theme::FS_SMALL), if sub.status.is_active() { p.ink } else { p.text2 }, (avail * 0.45).max(80.0).min(avail));
                                let act_x = role_r.right() + 8.0;
                                let act_w = (right_edge - act_x).max(0.0);
                                if act_w > 32.0 {
                                    let act_txt = if sub.queued_messages > 0 {
                                        format!("{} · {} na fila", sub.activity, sub.queued_messages)
                                    } else {
                                        sub.activity.clone()
                                    };
                                    paint_elided(ui.painter(), egui::pos2(act_x, r.center().y), &act_txt, FontId::proportional(theme::FS_CAPTION), p.text3, act_w);
                                }
                                // Clique na área do título também abre o subagente.
                                let title_hit = egui::Rect::from_min_max(r.min, egui::pos2(right_edge.max(r.left()), r.bottom()));
                                if ui.interact(title_hit, row_resp.id.with("open-hit"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    open_detail = Some(sub.id.clone());
                                }

                                // Mini-campo inline de intervenção rápida quando acionado.
                                let inline_open = self.subagent_ui.inline_steer_for.as_ref().is_some_and(|(s, id)| *s == sid && id == &sub.id) && sub.status.is_active();
                                if inline_open {
                                    ui.horizontal(|ui| {
                                        ui.add_space(24.0);
                                        let field_id = Id::unique(("sub-inline-steer", sid, &sub.id));
                                        let w = (ui.available_width() - 180.0).max(140.0);
                                        let resp = egui::Frame::new()
                                            .fill(p.surface)
                                            .stroke(Stroke::new(1.0, p.border_strong))
                                            .corner_radius(CornerRadius::same(theme::ROW_RADIUS))
                                            .inner_margin(Margin::symmetric(8, 2))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    TextEdit::singleline(&mut self.subagent_ui.draft)
                                                        .id(field_id)
                                                        .frame(egui::Frame::NONE)
                                                        .desired_width(w)
                                                        .font(FontId::proportional(theme::FS_SMALL))
                                                        .hint_text(RichText::new("Orientar subagente… (Enter intervém agora)").color(p.text3)),
                                                )
                                            })
                                            .inner;
                                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                        let ready = !self.subagent_ui.draft.trim().is_empty();
                                        if ready && (enter || Btn::new("Agora", Kind::Secondary).small().show(ui, &p).on_hover_text("Intervenção imediata (steer); retoma se pausado").clicked()) {
                                            send_inline = Some((sub.id.clone(), self.subagent_ui.draft.trim().to_string(), true));
                                        }
                                        if ready && Btn::new("Na fila", Kind::Ghost).small().show(ui, &p).on_hover_text("Executa logo após a etapa atual deste subagente").clicked() {
                                            send_inline = Some((sub.id.clone(), self.subagent_ui.draft.trim().to_string(), false));
                                        }
                                        if icon_button(ui, "✕", "Fechar", &p).clicked() {
                                            self.subagent_ui.inline_steer_for = None;
                                        }
                                    });
                                }
                            }
                        });
                    }
                });
        }
        ui.add_space(6.0);

        if toggle_strip {
            self.subagent_ui.strip_open.insert(sid, !open);
        }
        if dismiss_done {
            let set = self.subagent_ui.dismissed.entry(sid).or_default();
            for s in &visible {
                if s.status.is_terminal() {
                    set.insert(s.id.clone());
                }
            }
            self.subagent_ui.strip_open.remove(&sid);
        }
        if let Some(id) = open_detail {
            self.subagent_ui.focus = Some((sid, id));
            self.subagent_ui.draft.clear();
        }
        if let Some(id) = toggle_inline_steer {
            if self.subagent_ui.inline_steer_for.as_ref().is_some_and(|(s, cur)| *s == sid && cur == &id) {
                self.subagent_ui.inline_steer_for = None;
            } else {
                self.subagent_ui.inline_steer_for = Some((sid, id));
                self.subagent_ui.draft.clear();
            }
        }
        if let Some((cwd, agent_sid)) = self.subagent_session_target(sid) {
            if let Some(id) = pause_id {
                crate::slim::subagent_pause(&cwd, &agent_sid, &id);
            }
            if let Some(id) = resume_id {
                crate::slim::subagent_resume(&cwd, &agent_sid, &id);
            }
            if let Some(id) = cancel_id {
                crate::slim::subagent_cancel(&cwd, &agent_sid, &id);
            }
            if let Some((id, msg, steer)) = send_inline {
                if crate::slim::subagent_message(&cwd, &agent_sid, &id, msg, steer) {
                    self.subagent_ui.draft.clear();
                    self.subagent_ui.inline_steer_for = None;
                }
            }
        }
    }

    /// Visão dedicada em tempo real ao clicar em um subagente na sidebar ou na faixa ativa.
    /// Retorna `true` se assumiu a renderização da área principal da conversa.
    pub(super) fn subagent_detail_view(&mut self, ui: &mut Ui, sid: u64) -> bool {
        let Some((focus_sid, sub_id)) = self.subagent_ui.focus.clone() else {
            return false;
        };
        if focus_sid != sid {
            return false;
        }
        let list = self.session_subagents(sid);
        let Some(sub) = list.into_iter().find(|s| s.id == sub_id) else {
            self.subagent_ui.focus = None;
            return false;
        };
        let p = self.palette;
        let reduce = self.store.settings.reduce_motion;
        let parent_title = self.store.session(sid).map(|s| s.title.clone()).unwrap_or_else(|| "Conversa".into());
        let full = ui.available_width();
        let col = chat_col(full, self.slide_pending).max(280.0);
        let side = ((full - col) / 2.0).max(16.0);

        let mut go_back = false;
        let mut do_pause = false;
        let mut do_resume = false;
        let mut do_cancel = false;
        let mut send_msg: Option<(String, bool)> = None;

        // Barra superior contextual com volta em 1 clique para a conversa pai + controles ao vivo.
        ui.horizontal(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(col);
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(p.raised)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin { left: 8, right: 8, top: 6, bottom: 6 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if Btn::new(&format!("← {}", elide_chars(&parent_title, 26)), Kind::Ghost)
                                .small()
                                .show(ui, &p)
                                .on_hover_text("Voltar para a conversa principal")
                                .clicked()
                            {
                                go_back = true;
                            }
                            let (sc, status_lbl) = subagent_status_style(sub.status, &p);
                            let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            paint_subagent_status_icon(ui, ir.center(), sub.status, &p, reduce);
                            ui.label(RichText::new(&sub.role).font(theme::medium(theme::FS_UI)));
                            providers::pill(ui, status_lbl, sc, 1.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if sub.status.is_active() {
                                    if Btn::new("Cancelar", Kind::Quiet).small().show(ui, &p).clicked() {
                                        do_cancel = true;
                                    }
                                    if sub.status == SubagentStatus::Paused {
                                        if Btn::new("Retomar", Kind::Secondary).small().show(ui, &p).clicked() {
                                            do_resume = true;
                                        }
                                    } else if Btn::new("Pausar", Kind::Secondary).small().show(ui, &p).clicked() {
                                        do_pause = true;
                                    }
                                }
                                let tok = sub.input_tokens + sub.output_tokens;
                                let meta = if tok > 0 {
                                    format!("{} · {} tokens", fmt_secs(sub.elapsed_ms / 1000), crate::agent::int_br(tok))
                                } else {
                                    fmt_secs(sub.elapsed_ms / 1000)
                                };
                                ui.label(RichText::new(meta).size(theme::FS_CAPTION).color(p.text3));
                            });
                        });
                    });
            });
        });

        ui.add_space(8.0);
        let composer_reserve = if sub.status.is_active() { 96.0 } else { 16.0 };
        let body_h = (ui.available_height() - composer_reserve).max(120.0);

        egui::ScrollArea::vertical()
            .id_salt(("subagent-detail", sid, &sub.id))
            .max_height(body_h)
            .auto_shrink([false, false])
            .stick_to_bottom(sub.status.is_active())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        // Tarefa delegada ao subagente.
                        if !sub.prompt_summary.is_empty() {
                            egui::Frame::new()
                                .fill(p.surface)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new("Tarefa delegada").size(theme::FS_CAPTION).color(p.text3));
                                    ui.add_space(2.0);
                                    ui.add(egui::Label::new(RichText::new(&sub.prompt_summary).size(theme::FS_SMALL).color(p.text2)).wrap());
                                });
                        }
                        // Mini-timeline de passos em tempo real.
                        if !sub.steps.is_empty() {
                            ui.label(RichText::new(format!("Passos ({})", sub.steps.len())).size(theme::FS_CAPTION).color(p.text3));
                            egui::Frame::new()
                                .fill(p.raised)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    for step in &sub.steps {
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
                                        let ic_pos = egui::pos2(r.left() + 8.0, r.center().y);
                                        if step.running {
                                            if reduce {
                                                ui.painter().circle_filled(ic_pos, 3.0, p.accent);
                                            } else {
                                                spinner(ui, ic_pos, 3.8, p.accent);
                                            }
                                        } else if step.is_error {
                                            paint_icon(ui.painter(), ic_pos, "fail", 11.5, p.danger);
                                        } else {
                                            let (g, _) = tool_icon(&step.name);
                                            paint_icon(ui.painter(), ic_pos, g, 12.0, p.text3);
                                        }
                                        let dur = if step.running { "...".to_string() } else { fmt_ms(step.duration_ms) };
                                        let dg = ui.painter().layout_no_wrap(dur, FontId::proportional(theme::FS_CAPTION), p.text3);
                                        let dx = r.right() - dg.size().x - 4.0;
                                        ui.painter().galley(egui::pos2(dx, r.center().y - dg.size().y / 2.0), dg, p.text3);
                                        let label = if step.target.is_empty() {
                                            step.name.clone()
                                        } else {
                                            format!("{} · {}", step.name, step.target)
                                        };
                                        paint_elided(ui.painter(), egui::pos2(r.left() + 22.0, r.center().y), &label, FontId::proportional(theme::FS_SMALL), if step.is_error { p.danger } else if step.running { p.ink } else { p.text2 }, (dx - r.left() - 30.0).max(0.0));
                                    }
                                });
                        }
                        // Atividade atual ao vivo.
                        if sub.status.is_active() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                paint_subagent_status_icon(ui, ir.center(), sub.status, &p, reduce);
                                ui.label(RichText::new(&sub.activity).size(theme::FS_SMALL).color(p.text2));
                                if sub.queued_messages > 0 {
                                    providers::pill(ui, &format!("{} na fila", sub.queued_messages), p.text2, 1.0);
                                }
                            });
                        }
                        // Saída em streaming ou resultado final.
                        let body = sub
                            .result
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| (!sub.live_text.trim().is_empty()).then_some(sub.live_text.as_str()));
                        if let Some(text) = body {
                            egui::Frame::new()
                                .fill(p.raised)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(14, 12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(egui::Label::new(RichText::new(text).size(theme::FS_READ).color(p.ink)).wrap().selectable(true));
                                });
                        }
                        if let Some(err) = &sub.error {
                            egui::Frame::new()
                                .fill(p.raised.lerp_to_gamma(p.danger, 0.06))
                                .stroke(Stroke::new(1.0, p.danger.gamma_multiply(0.35)))
                                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(egui::Label::new(RichText::new(err).size(theme::FS_SMALL).color(p.danger)).wrap().selectable(true));
                                });
                        }
                        ui.add_space(12.0);
                    });
                });
            });

        // Composer dedicado para intervir no subagente (Enter = na fila, ⌥ Enter / Intervir agora = steer imediato).
        if sub.status.is_active() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    let edit_id = Id::unique(("subagent-composer", sid, &sub.id));
                    let focused = ui.memory(|m| m.has_focus(edit_id));
                    let alt_enter = focused && consume_exact_key(ui, egui::Modifiers::ALT, Key::Enter);
                    let plain_enter = focused && consume_exact_key(ui, egui::Modifiers::NONE, Key::Enter);
                    egui::Frame::new()
                        .fill(p.raised)
                        .stroke(Stroke::new(1.0, if focused { p.border_strong } else { p.border }))
                        .corner_radius(CornerRadius::same(theme::COMPOSER_RADIUS))
                        .inner_margin(Margin { left: 12, right: 8, top: 8, bottom: 8 })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let hint = if sub.status == SubagentStatus::Paused {
                                "Enviar instrução e retomar este subagente…"
                            } else {
                                "Orientar subagente: Enter põe na fila, ⌥ Enter intervém agora (⇧ Enter nova linha)"
                            };
                            ui.add(
                                TextEdit::multiline(&mut self.subagent_ui.draft)
                                    .id(edit_id)
                                    .frame(egui::Frame::NONE)
                                    .desired_rows(1)
                                    .desired_width(f32::INFINITY)
                                    .font(FontId::proportional(theme::FS_UI))
                                    .hint_text(RichText::new(hint).color(p.text3)),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Sem precisar pausar · retoma automaticamente se estiver pausado").size(theme::FS_CAPTION).color(p.text3));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let ready = !self.subagent_ui.draft.trim().is_empty();
                                    let steer_lbl = if sub.status == SubagentStatus::Paused { "Enviar e retomar" } else { "Intervir agora" };
                                    if ui.add_enabled_ui(ready, |ui| Btn::new(steer_lbl, Kind::Primary).small().show(ui, &p).clicked()).inner || (ready && alt_enter) {
                                        send_msg = Some((self.subagent_ui.draft.trim().to_string(), true));
                                    }
                                    if sub.status != SubagentStatus::Paused
                                        && (ui.add_enabled_ui(ready, |ui| Btn::new("Na fila", Kind::Secondary).small().show(ui, &p).clicked()).inner || (ready && plain_enter))
                                    {
                                        send_msg = Some((self.subagent_ui.draft.trim().to_string(), false));
                                    } else if sub.status == SubagentStatus::Paused && ready && plain_enter {
                                        send_msg = Some((self.subagent_ui.draft.trim().to_string(), true));
                                    }
                                });
                            });
                        });
                });
            });
        }

        if go_back {
            self.subagent_ui.focus = None;
        }
        if let Some((cwd, agent_sid)) = self.subagent_session_target(sid) {
            if do_pause {
                crate::slim::subagent_pause(&cwd, &agent_sid, &sub.id);
            }
            if do_resume {
                crate::slim::subagent_resume(&cwd, &agent_sid, &sub.id);
            }
            if do_cancel {
                crate::slim::subagent_cancel(&cwd, &agent_sid, &sub.id);
            }
            if let Some((msg, steer)) = send_msg {
                if crate::slim::subagent_message(&cwd, &agent_sid, &sub.id, msg, steer) {
                    self.subagent_ui.draft.clear();
                    self.toast(if steer { "Instrução enviada ao subagente." } else { "Instrução colocada na fila do subagente." });
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subagents_command_parses_and_builds_parallel_directive() {
        assert_eq!(subagents_task("/subagents"), Some(""));
        assert_eq!(subagents_task("/subagents   analise os módulos  "), Some("analise os módulos"));
        assert_eq!(subagents_task("/subagentsx foo"), None);
        assert_eq!(subagents_task("oi /subagents foo"), None);
        let prompt = compose_subagents_prompt("audite auth e billing");
        assert!(prompt.contains("audite auth e billing"));
        assert!(prompt.contains("subagent"));
        assert!(prompt.contains("6"));
    }

    fn info(status: SubagentStatus) -> SubagentInfo {
        SubagentInfo {
            id: "s1".into(),
            role: "Auditar auth".into(),
            prompt_summary: String::new(),
            mode: slim_core::OperatingMode::Auto,
            status,
            activity: String::new(),
            steps: Vec::new(),
            live_text: String::new(),
            result: None,
            error: None,
            elapsed_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            pending_steers: 0,
            queued_messages: 0,
        }
    }

    fn step(name: &str, target: &str, running: bool) -> crate::slim::SubagentStep {
        crate::slim::SubagentStep { id: name.into(), name: name.into(), target: target.into(), running, is_error: false, duration_ms: 0, preview: String::new() }
    }

    #[test]
    fn subagent_now_line_describes_live_work() {
        let mut s = info(SubagentStatus::Running);
        // Sem passo nem atividade: frase genérica.
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Trabalhando…"));
        // Atividade do motor (só a primeira linha não vazia).
        s.activity = "\n  Pensando…  \nresto".into();
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Pensando…"));
        // O passo em andamento vence a atividade, com o verbo no gerúndio.
        s.steps = vec![step("grep", "token", false), step("read", "src/auth.rs", true)];
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Lendo src/auth.rs"));
        s.steps = vec![step("bash", "cargo test", true)];
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando cargo test"));
        // Ferramenta sem alvo: só o verbo.
        s.steps = vec![step("bash", "", true)];
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando"));
        // Mensagens na fila ficam à parte (a frase pode ser cortada, a fila não).
        assert_eq!(queue_note(&s), None);
        s.queued_messages = 2;
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Rodando"));
        assert_eq!(queue_note(&s).as_deref(), Some("2 na fila"));
        s.status = SubagentStatus::Completed;
        assert_eq!(queue_note(&s), None, "terminado não tem fila");
    }

    #[test]
    fn subagent_now_line_for_paused_queued_and_finished() {
        let mut s = info(SubagentStatus::Paused);
        s.steps = vec![step("read", "a.rs", true)];
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Pausado"));
        s.status = SubagentStatus::Queued;
        assert_eq!(subagent_now_line(&s).as_deref(), Some("Aguardando vaga"));
        for done in [SubagentStatus::Completed, SubagentStatus::Cancelled, SubagentStatus::Failed] {
            s.status = done;
            assert_eq!(subagent_now_line(&s), None, "{done:?} volta ao formato de 1 linha");
        }
    }

    #[test]
    fn subagent_meta_is_time_while_active_and_steps_without_duration() {
        let mut s = info(SubagentStatus::Running);
        assert_eq!(subagent_meta(&s), "0 s");
        s.elapsed_ms = 75_000;
        assert_eq!(subagent_meta(&s), "1 min");
        s.status = SubagentStatus::Completed;
        assert_eq!(subagent_meta(&s), "1 min");
        s.elapsed_ms = 400;
        s.steps = vec![step("read", "a", false)];
        assert_eq!(subagent_meta(&s), "1 passo");
        s.steps.push(step("read", "b", false));
        assert_eq!(subagent_meta(&s), "2 passos");
        assert_eq!(compact_secs(59), "59 s");
        assert_eq!(compact_secs(3599), "59 min");
        assert_eq!(compact_secs(7300), "2 h");
    }

    #[test]
    fn group_counts_and_summary() {
        let list: Vec<SubagentInfo> = [SubagentStatus::Running, SubagentStatus::Queued, SubagentStatus::Paused, SubagentStatus::Completed, SubagentStatus::Failed]
            .into_iter()
            .map(info)
            .collect();
        let c = group_counts(&list);
        assert_eq!(c, GroupCounts { total: 5, running: 1, queued: 1, paused: 1, failed: 1 });
        assert_eq!(group_summary(&c), "5 subagentes · 1 rodando · 1 na fila · 1 pausado · 1 falhou");
        let paused = group_counts(&[info(SubagentStatus::Paused), info(SubagentStatus::Paused), info(SubagentStatus::Failed), info(SubagentStatus::Failed)]);
        assert_eq!(group_summary(&paused), "4 subagentes · 2 pausados · 2 falharam");
        assert_eq!(group_summary(&group_counts(&[info(SubagentStatus::Completed)])), "1 subagente");
        assert_eq!(group_counts(&[]), GroupCounts::default());
    }

    #[test]
    fn status_transition_only_flags_changes_seen_live() {
        let ctx = egui::Context::default();
        let id = Id::new("sub-status-test");
        // Primeira vez: sem transição (nada de ✓ "acabou de terminar" ao abrir o app).
        let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
        assert_eq!(from, SubagentStatus::Completed);
        assert!(age.is_infinite());
        // Mesmo estado de novo: continua sem transição.
        assert!(status_transition(&ctx, id, SubagentStatus::Completed).1.is_infinite());

        let id = Id::new("sub-status-test-2");
        status_transition(&ctx, id, SubagentStatus::Running);
        let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
        assert_eq!(from, SubagentStatus::Running, "lembra de onde veio para esmaecer o ícone");
        assert_eq!(age, 0.0);
        let (from, age) = status_transition(&ctx, id, SubagentStatus::Completed);
        assert_eq!(from, SubagentStatus::Running);
        assert!(age.is_finite() && age >= 0.0);
    }

    #[test]
    fn subagents_panel_opens_once_per_batch_and_never_steals_an_open_tab() {
        let dir = std::env::temp_dir().join(format!("slim-sub-auto-{}", std::process::id()));
        let mut st = Store::default();
        let pid = st.add_project("p", dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        app.store.session_mut(sid).unwrap().agent_session = Some("auto-test".into());
        let set = |status: SubagentStatus| crate::slim::demo_live_subagents(&dir, "auto-test", vec![info(status)]);

        app.auto_open_subagents_panel();
        assert!(!app.store.settings.show_workspace, "sem subagentes, nada abre");
        set(SubagentStatus::Running);
        app.auto_open_subagents_panel();
        assert!(app.store.settings.show_workspace);
        assert!(app.ws.tab == Some(WsTab::Subagents), "abre direto na aba dos subagentes");
        // A pessoa fecha: no mesmo lote o painel não volta.
        app.store.settings.show_workspace = false;
        app.auto_open_subagents_panel();
        assert!(!app.store.settings.show_workspace);
        // Todos terminam e um lote novo começa: abre de novo.
        set(SubagentStatus::Completed);
        app.auto_open_subagents_panel();
        set(SubagentStatus::Paused);
        app.auto_open_subagents_panel();
        assert!(app.store.settings.show_workspace);
        // Painel já aberto em outra aba: fica nela.
        app.ws.tab = Some(WsTab::Files);
        set(SubagentStatus::Cancelled);
        app.auto_open_subagents_panel();
        set(SubagentStatus::Queued);
        app.auto_open_subagents_panel();
        assert!(app.ws.tab == Some(WsTab::Files));
        crate::slim::demo_live_subagents(&dir, "auto-test", Vec::new());
    }

    #[test]
    fn completed_tone_settles_from_green_to_neutral() {
        let p = crate::theme::LIGHT;
        assert_eq!(subagent_tone(SubagentStatus::Completed, 0.0, &p), p.success);
        assert_eq!(subagent_tone(SubagentStatus::Completed, 1.0, &p), p.text3);
        assert_eq!(subagent_tone(SubagentStatus::Paused, 0.0, &p), p.warning);
        assert_eq!(subagent_tone(SubagentStatus::Failed, 1.0, &p), p.danger);
    }
}
