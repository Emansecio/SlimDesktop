//! Modo swarm dentro do app: `/swarm <tarefa>` transforma a sessão no coordenador, o motor de
//! cada swarm (`crate::swarm::engine`) cria e acorda as sessões dos agentes, e a faixa acima do
//! campo mostra o swarm e o botão de parar. Plano e fases em `SWARM.md`.

use super::*;
use crate::swarm::engine::{Engine, Host, RunState, Stop};
use crate::swarm::mentions::COORDINATOR;
use crate::swarm::roster::{MemberSpec, Role, Workspace};
use crate::swarm::worktree::{self, Pending};

/// Comando que começa um swarm na sessão.
pub(super) const SWARM_COMMAND: &str = "/swarm";
/// De quanto em quanto tempo o app olha o quadro enquanto um swarm trabalha (baixo para que
/// pedidos MCP e novos posts apareçam quase em tempo real).
pub(super) const SWARM_POLL: Duration = Duration::from_secs(1);
/// Nome do servidor MCP do quadro (as ferramentas viram `mcp__slim_swarm__board_post`…).
const MCP_SERVER: &str = "slim_swarm";
const COORDINATOR_PROMPT: &str = include_str!("../swarm/prompts/coordinator.md");
const WORKER_PROMPT: &str = include_str!("../swarm/prompts/worker.md");
const VERIFIER_PROMPT: &str = include_str!("../swarm/prompts/verifier.md");
const MONITOR_PROMPT: &str = include_str!("../swarm/prompts/monitor.md");
const NARRATOR_PROMPT: &str = include_str!("../swarm/prompts/narrator.md");
/// Modelos do agente de teste (o `--self-test` e os testes escolhem entre eles).
const MOCK_MODELS: [&str; 2] = ["mock-small", "mock-large"];
/// Quantos modelos do catálogo o `team models` lista (o resto pede o nome exato).
const MAX_MODELS: usize = 64;

/// As instruções do papel.
fn role_prompt(member: &str, role: Role) -> &'static str {
    match role {
        _ if member == COORDINATOR => COORDINATOR_PROMPT,
        Role::Verifier => VERIFIER_PROMPT,
        Role::Monitor => MONITOR_PROMPT,
        Role::Narrator => NARRATOR_PROMPT,
        Role::Worker | Role::Coordinator => WORKER_PROMPT,
    }
}

/// A tarefa depois de `/swarm` (o comando sozinho dá `Some("")`); `None` se não é o comando.
pub(super) fn swarm_task(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(SWARM_COMMAND)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// A conversa já começou no agente do projeto: o papel do coordenador, que vai na primeira
/// mensagem, não chegaria mais a ela.
fn too_late_to_coordinate(s: &store::Session, agent: AgentKind) -> bool {
    s.agent_session.is_some() && s.agent_session_kind == Some(agent)
}

/// O erro com que o último turno acabou, se acabou com erro. O erro nem sempre vem por último
/// (pode vir antes da linha de fim): vale o erro mais novo desde a última mensagem enviada.
pub(super) fn turn_error(messages: &[Msg]) -> Option<String> {
    messages
        .iter()
        .rev()
        .take_while(|m| !matches!(m, Msg::User { .. }))
        .find_map(|m| match m {
            Msg::Status {
                text,
                is_error: true,
                ..
            } => Some(text.clone()),
            _ => None,
        })
}

/// O erro que o motor do swarm fica sabendo. Um erro no meio de um turno que depois concluiu (um
/// servidor MCP que não subiu, por exemplo) não é falha do turno: o agente não aparece como
/// "Falhou" nem o coordenador é avisado. O de cota conta sempre: ele pausa o agente.
pub(super) fn turn_failure(messages: &[Msg]) -> Option<String> {
    let done = messages.iter().rev().take_while(|m| !matches!(m, Msg::User { .. })).any(|m| matches!(m, Msg::Status { text, is_error: false, .. } if text.starts_with("Concluído")));
    turn_error(messages).filter(|e| !done || crate::swarm::quota::is_quota_error(e))
}

/// Id de swarm vira nome de pasta: só letras, algarismos e hífen.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// O servidor do quadro que o agente recebe (o próprio app em modo `--swarm-mcp`) e as
/// instruções do papel.
pub(super) fn swarm_run_for(exe: &Path, dir: &Path, member: &str, role: Role) -> agent::SwarmRun {
    let args = vec![
        "--swarm-mcp".to_string(),
        dir.to_string_lossy().into_owned(),
        member.to_string(),
    ];
    agent::SwarmRun {
        server: MCP_SERVER.into(),
        command: exe.to_string_lossy().into_owned(),
        args,
        system_prompt: format!(
            "{}\n\nYour name on the board is @{member}.",
            role_prompt(member, role).trim()
        ),
    }
}

impl App {
    /// Abre os swarms das sessões salvas (todos os agentes dormem até alguém chamá-los).
    pub(super) fn load_swarms(&mut self) {
        let ids: HashSet<String> = self
            .store
            .sessions
            .iter()
            .filter_map(|s| s.swarm.as_ref())
            .map(|l| l.id.clone())
            .filter(|id| safe_id(id))
            .collect();
        for id in ids {
            if let Ok(e) = Engine::open(&self.swarm.root.join(&id)) {
                self.swarm.engines.insert(id, e);
            }
        }
    }

    /// Antes de mandar a mensagem: `/swarm <tarefa>` cria o swarm com esta sessão como
    /// coordenador; num agente de swarm, a sua mensagem o acorda. Devolve o texto que o agente
    /// recebe, ou `None` quando não há o que rodar (o erro já está na conversa).
    pub(super) fn swarm_on_send(&mut self, sid: u64, text: &str) -> Option<String> {
        let session = self.store.session(sid)?;
        if let Some(link) = session.swarm.clone() {
            if let Some(e) = self.swarm.engines.get_mut(&link.id) {
                e.user_message(sid);
            }
            return Some(text.to_string());
        }
        let Some(task) = swarm_task(text) else {
            return Some(text.to_string());
        };
        let project = self.store.project(session.project_id)?.clone();
        if task.is_empty() {
            self.push_status(sid, "Escreva a tarefa depois de /swarm, por exemplo: /swarm audite o login e corrija o que achar.".into(), true);
            return None;
        }
        // O papel do coordenador vai na primeira mensagem da conversa: numa conversa já começada
        // (que a próxima mensagem retomaria) ele não chegaria.
        if too_late_to_coordinate(session, project.agent) {
            self.push_status(sid, format!("No {}, comece o swarm numa sessão nova: as instruções do coordenador vão na primeira mensagem da conversa.", project.agent.label()), true);
            return None;
        }
        let model = session
            .model_override
            .clone()
            .unwrap_or_else(|| project.model.clone());
        let task = task.to_string();
        let engine = match Engine::create(&self.swarm.root, project.id, sid, project.agent, &model)
        {
            Ok(e) => e,
            Err(e) => {
                self.push_status(sid, format!("Não consegui criar o swarm: {e}"), true);
                return None;
            }
        };
        if let Some(s) = self.store.session_mut(sid) {
            s.swarm = Some(store::SwarmLink {
                id: engine.id().to_string(),
                member: COORDINATOR.into(),
                role: Role::Coordinator,
            });
        }
        let mut engine = engine;
        // O coordenador começa a trabalhar agora: não está dormindo à espera do quadro.
        engine.user_message(sid);
        let id = engine.id().to_string();
        self.swarm.engines.insert(id, engine);
        // Abre o painel do swarm automaticamente para dar visibilidade imediata da equipe.
        self.swarm.ui.open = true;
        self.mark_dirty();
        Some(format!("Start a swarm for this task.\n\n{task}"))
    }

    /// O swarm no menu de modo: `None` numa sessão que já é de swarm (não há o que ligar);
    /// `Some(true)` quando a próxima mensagem faz desta sessão o coordenador; `Some(false)` numa
    /// conversa já começada, em que ligar o swarm abre uma sessão nova.
    pub(super) fn swarm_offer(&self, sid: Option<u64>) -> Option<bool> {
        let Some(s) = sid.and_then(|id| self.store.session(id)) else {
            return Some(true);
        };
        if s.swarm.is_some() {
            return None;
        }
        Some(
            !self
                .store
                .project(s.project_id)
                .is_some_and(|pr| too_late_to_coordinate(s, pr.agent)),
        )
    }

    /// Liga ou desliga o swarm da próxima mensagem: põe ou tira o `/swarm` do começo do campo,
    /// sem perder o que já foi escrito. Numa conversa já começada, leva o texto para uma sessão
    /// nova do projeto, onde ele pode virar o coordenador.
    pub(super) fn toggle_swarm(&mut self, sid: Option<u64>, pid: u64) {
        if swarm_task(&self.composer).is_some() {
            let rest = self.composer.trim_start()[SWARM_COMMAND.len()..].trim_start();
            self.composer = rest.to_string();
            return;
        }
        let text = std::mem::take(&mut self.composer);
        if self.swarm_offer(sid) == Some(false) {
            self.new_session_in(pid);
        }
        self.composer = format!("{SWARM_COMMAND} {}", text.trim_start());
    }

    /// O que a sessão de um agente recebe a mais: o servidor do quadro e as instruções do papel.
    pub(super) fn swarm_run(&self, link: &store::SwarmLink) -> Option<agent::SwarmRun> {
        if !safe_id(&link.id) {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        Some(swarm_run_for(
            &exe,
            &self.swarm.root.join(&link.id),
            &link.member,
            link.role,
        ))
    }

    /// A pessoa respondeu a um pedido de integração (botões da faixa do swarm).
    pub(super) fn swarm_land_answer(&mut self, swarm: &str, member: &str, accept: bool) {
        let Some(mut e) = self.swarm.engines.remove(swarm) else {
            return;
        };
        let shown = e.land_decided(member, accept, self);
        self.swarm.engines.insert(swarm.to_string(), e);
        match shown {
            Ok(t) => self.toast_with(t, ToastIcon::Ok, None),
            Err(t) => self.toast_error(t),
        }
    }

    /// Depois de ler a saída dos agentes: turnos que acabaram (dormir ou acordar de novo) e o
    /// quadro de cada swarm (pedidos, campainhas, teto de custo). Com `immediate`, consulta o
    /// quadro na hora (ex.: logo após um agente concluir uma chamada MCP do swarm).
    pub(super) fn swarm_pump(&mut self, ended: &[u64], immediate: bool) {
        crate::swarm::inprocess::mark_hub_active();
        if self.swarm.engines.is_empty() {
            // Sem swarm não há silêncio a vigiar (o app não fica acordando à toa).
            self.swarm.quiet = None;
            return;
        }
        let has_rpcs = crate::swarm::inprocess::has_pending_rpcs();
        let due = immediate
            || !ended.is_empty()
            || has_rpcs
            || self.swarm.polled.is_none_or(|t| t.elapsed() >= SWARM_POLL);
        if !due {
            return;
        }
        self.swarm.polled = Some(Instant::now());
        // Fora do `App` enquanto o motor usa o `App` como `Host`.
        let mut swarms = std::mem::take(&mut self.swarm.engines);
        let mut touched = HashSet::new();
        for rpc in crate::swarm::inprocess::take_rpcs() {
            let res = match swarms.values_mut().find(|e| e.dir == rpc.dir) {
                Some(e) => {
                    touched.insert(e.id().to_string());
                    e.handle_inprocess(&rpc.actor, &rpc.args, self)
                }
                None => Err("swarm engine is not loaded".into()),
            };
            let _ = rpc.reply.send(res);
        }
        for &sid in ended {
            let Some(s) = self.store.session(sid) else {
                continue;
            };
            let Some(link) = s.swarm.clone() else {
                continue;
            };
            let error = turn_failure(&s.messages);
            if let Some(e) = swarms.get_mut(&link.id) {
                if self.swarm.halted.remove(&sid) {
                    e.halted(sid);
                } else {
                    e.turn_ended(sid, error.as_deref(), self);
                }
            }
            touched.insert(link.id);
        }
        // Só quem tem agente trabalhando escreve no quadro: os outros swarms não são lidos. Nesses,
        // o vigia do silêncio confere se todos ficaram esperando sem o trabalho ter acabado.
        let now = Instant::now();
        let mut quiet: Option<Duration> = None;
        for (id, e) in swarms.iter_mut() {
            if touched.contains(id) || e.roster.active().any(|m| self.busy(m.spec.session_id)) {
                let _ = e.poll(self);
                // Se o último agente terminou neste ciclo e `poll` não acordou ninguém, agenda o
                // vigia de silêncio imediatamente em vez de dormir sem próximo repaint.
                if !e.roster.active().any(|m| self.busy(m.spec.session_id))
                    && let Some(wait) = e.idle_tick(self, now)
                {
                    quiet = Some(quiet.map_or(wait, |q| q.min(wait)));
                }
            } else if let Some(wait) = e.idle_tick(self, now) {
                quiet = Some(quiet.map_or(wait, |q| q.min(wait)));
            }
        }
        self.swarm.quiet = quiet;
        self.swarm.engines = swarms;
    }

    /// Algum swarm com agente trabalhando (o app continua olhando o quadro sem eventos de tela).
    pub(super) fn swarm_busy(&self) -> bool {
        !self.swarm.rings.is_empty()
            || self
                .swarm
                .engines
                .values()
                .any(|e| !e.meta.stopped && e.roster.active().any(|m| self.busy(m.spec.session_id)))
    }

    fn with_engine<R>(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Engine, &mut Self) -> R,
    ) -> Option<R> {
        let mut e = self.swarm.engines.remove(id)?;
        let out = f(&mut e, self);
        self.swarm.engines.insert(id.to_string(), e);
        Some(out)
    }

    /// Barra fina do teto: neutra, amarela a partir do aviso e vermelha no teto.
    fn budget_bar(ui: &mut Ui, p: &Palette, id: Id, used: f64) {
        let (r, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        let pct = (used * 100.0).round().clamp(0.0, 999.0) as u32;
        // A barra enche até o valor novo em vez de saltar; a cor segue o que está desenhado.
        let used = f64::from(ease_to(ui.ctx(), id, used as f32, theme::MOTION_PAGE));
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::ProgressIndicator,
                true,
                format!("{pct}% do teto do swarm"),
            )
        });
        let color = if used >= 1.0 {
            p.danger
        } else if used >= crate::swarm::engine::BUDGET_WARN {
            p.warning
        } else {
            p.text3
        };
        ui.painter()
            .rect_filled(r, CornerRadius::same(theme::RADIUS_XXS), p.hover);
        let mut fill = r;
        fill.set_width(r.width() * used.clamp(0.0, 1.0) as f32);
        if fill.width() > 0.5 {
            ui.painter()
                .rect_filled(fill, CornerRadius::same(theme::RADIUS_XXS), color);
        }
        resp.on_hover_text(format!("{pct}% do teto"));
    }

    /// Faixa discreta acima do campo nas sessões de um swarm: uma única linha limpa com estado,
    /// contagem de agentes/tokens, atalho do painel e "Parar".
    pub(super) fn swarm_strip(&mut self, ui: &mut Ui, sid: u64) {
        let Some(link) = self.store.session(sid).and_then(|s| s.swarm.clone()) else {
            return;
        };
        let Some(e) = self.swarm.engines.get(&link.id) else {
            return;
        };
        let p = self.theme.palette;
        let title = if e.title().is_empty() {
            "Swarm".to_string()
        } else {
            e.title().to_string()
        };
        let active = e.roster.active().count();
        let stopped = e.meta.stopped.then(|| e.meta.stop_reason.clone());
        let done = !e.meta.stopped && e.is_done();
        let mut working_count = 0usize;
        let mut needs_count = 0usize;
        let mut calls: Vec<String> = Vec::new();
        for m in e.roster.active() {
            match e.state(&m.spec.name, self) {
                crate::swarm::engine::State::Working => working_count += 1,
                crate::swarm::engine::State::NeedsYou => {
                    needs_count += 1;
                    calls.push(format!("@{} precisa de você", m.spec.name));
                }
                crate::swarm::engine::State::Stuck => {
                    calls.push(format!("@{} parece travado", m.spec.name));
                }
                crate::swarm::engine::State::Failed => {
                    calls.push(format!("o último turno de @{} falhou", m.spec.name));
                }
                _ => {}
            }
        }
        let land_count = e.lands_asked().len();
        let live = !e.meta.stopped && (working_count > 0 || needs_count > 0);
        let tokens = e.tokens(self);
        let weighted = e.weighted_tokens(self);
        let budget_tokens = e.meta.budget_tokens;
        let raise = if e.meta.tokens_at_stop > 0 {
            format!(
                " com mais {}",
                fmt_tokens(crate::swarm::engine::DEFAULT_BUDGET_TOKENS)
            )
        } else {
            String::new()
        };
        let agents = plural(active, "agente", "agentes");
        let used = (!e.meta.stopped && budget_tokens > 0)
            .then(|| weighted as f64 / budget_tokens as f64);
        let near = used.is_some_and(|u| u >= crate::swarm::engine::BUDGET_WARN);
        let meta = if near {
            format!("{agents} · {} · perto do teto", fmt_tokens(tokens))
        } else if tokens > 0 {
            format!("{agents} · {}", fmt_tokens(tokens))
        } else {
            agents.clone()
        };
        let meta_tip = if budget_tokens > 0 {
            if weighted != tokens {
                format!(
                    "{agents} · {} ponderados de {} ({} brutos)",
                    agent::int_br(weighted),
                    agent::int_br(budget_tokens),
                    agent::int_br(tokens)
                )
            } else {
                format!(
                    "{agents} · {} de {} tokens",
                    agent::int_br(tokens),
                    agent::int_br(budget_tokens)
                )
            }
        } else if weighted != tokens && weighted > 0 {
            format!(
                "{agents} · {} tokens ({} ponderados por cache)",
                agent::int_br(tokens),
                agent::int_br(weighted)
            )
        } else {
            format!("{agents} · {} tokens", agent::int_br(tokens))
        };
        let swarm_name = title.clone();
        let panel_open = self.swarm_panel_shown();
        let pending_total = needs_count + land_count;
        let mut stop = false;
        let mut open_panel = false;
        if !calls.is_empty() {
            announce(ui, Id::unique(("aviso-swarm", sid)), &calls.join("; "));
        }
        dock_row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(DOCK_ROW_H);
                // O ponto de estado na coluna dos ícones das outras faixas.
                ui.add_space(DOCK_ICON_X - 5.0);
                let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                let dot_c = dr.center();
                if pending_total > 0 {
                    ui.painter().circle_filled(dot_c, 3.0, p.warning);
                    crate::app::swarm_panel::paint_live_pulse(
                        ui,
                        ui.painter(),
                        dot_c,
                        3.0,
                        p.warning,
                    );
                } else if live {
                    ui.painter().circle_filled(dot_c, 3.0, p.ink);
                    crate::app::swarm_panel::paint_live_pulse(ui, ui.painter(), dot_c, 3.0, p.ink);
                } else if done {
                    ui.painter().circle_filled(dot_c, 3.0, p.success);
                } else {
                    ui.painter()
                        .circle_stroke(dot_c, 2.8, Stroke::new(1.2, p.text3));
                }
                ui.label(
                    RichText::new(&title)
                        .font(theme::medium(theme::FS_SMALL))
                        .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &stopped {
                        None => {
                            stop = text_link(ui, "Parar", theme::FS_CAPTION, &p)
                                .on_hover_text("Parar todos os agentes do swarm")
                                .clicked()
                        }
                        Some(why) => {
                            ui.label(
                                RichText::new(format!(
                                    "Parado ({why}) · escreva para retomar{raise}"
                                ))
                                .color(p.text3)
                                .size(theme::FS_CAPTION),
                            );
                        }
                    }
                    if !panel_open {
                        ui.add_space(theme::SPACE_M);
                        let label = if pending_total > 0 {
                            format!("Painel ({pending_total})")
                        } else {
                            "Painel".to_string()
                        };
                        open_panel = text_link(ui, &label, theme::FS_CAPTION, &p).clicked();
                    }
                    ui.add_space(theme::SPACE_M);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(crate::app::swarm_panel::tabular(
                                ui,
                                &meta,
                                theme::FS_CAPTION,
                                p.text3,
                            ))
                            .truncate(),
                        )
                        .on_hover_text(&meta_tip);
                    });
                });
            });
            // A barra de teto só aparece quando já passou da metade ou está perto do limite.
            if let Some(u) = used.filter(|u| *u >= 0.5) {
                ui.add_space(theme::SPACE_XS);
                Self::budget_bar(ui, &p, Id::unique(("swarm-budget", sid)), u);
            }
        });
        if near {
            if self.swarm.ui.warned.insert(link.id.clone()) {
                self.toast_with(
                    format!(
                        "{swarm_name} já gastou {}% do teto.",
                        (crate::swarm::engine::BUDGET_WARN * 100.0).round() as u32
                    ),
                    ToastIcon::Info,
                    None,
                );
            }
        } else {
            self.swarm.ui.warned.remove(&link.id);
        }
        if open_panel {
            self.swarm.ui.open = true;
        }
        if stop {
            self.with_engine(&link.id, |e, this| e.stop(this, Stop::Person));
        }
    }

    fn swarm_coordinator(&self, swarm: &str) -> Option<&store::Session> {
        self.store
            .sessions
            .iter()
            .map(std::sync::Arc::as_ref)
            .find(|s| {
                s.swarm
                    .as_ref()
                    .is_some_and(|l| l.id == swarm && l.member == COORDINATOR)
            })
    }

    /// O motor só age em sessões de swarm que ainda existem e não foram arquivadas: um número de
    /// sessão escrito à mão no quadro não alcança as suas outras conversas.
    fn swarm_member(&self, session: u64) -> bool {
        self.store
            .session(session)
            .is_some_and(|s| s.swarm.is_some() && !s.archived)
    }
}

/// Teste real (`--swarm-live`): o app sem ninguém olhando a tela roda um swarm de verdade até o
/// coordenador dar `team done`, o teto de custo parar tudo ou o tempo acabar.
impl App {
    /// Manda `/swarm <tarefa>` na sessão, com os swarms em `root` (fora dos dados do app) e o teto
    /// de tokens dado.
    pub fn swarm_live_start(
        &mut self,
        root: PathBuf,
        sid: u64,
        task: &str,
        budget_tokens: u64,
    ) -> Result<(), String> {
        self.swarm.root = root;
        self.send(sid, format!("{SWARM_COMMAND} {task}"));
        let link = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.clone())
            .ok_or("o /swarm não criou o swarm")?;
        let e = self
            .swarm
            .engines
            .get_mut(&link.id)
            .ok_or("o motor do swarm não abriu")?;
        e.meta.budget_tokens = budget_tokens;
        Ok(())
    }

    /// Um quadro do teste: recusa pedidos de permissão (anotando-os) e diz se o coordenador já
    /// deu `team done`, se o swarm parou e se alguém ainda trabalha.
    pub fn swarm_live_tick(&mut self, sid: u64, refused: &mut Vec<String>) -> (bool, bool, bool) {
        // SLIM_SWARM_LAND=accept|refuse faz o papel da pessoa nos pedidos de integração (sem a
        // variável eles ficam esperando, como na tela).
        if let Some(accept) = std::env::var("SLIM_SWARM_LAND")
            .ok()
            .and_then(|v| match v.as_str() {
                "accept" => Some(true),
                "refuse" => Some(false),
                _ => None,
            })
            && let Some(id) = self
                .store
                .session(sid)
                .and_then(|s| s.swarm.as_ref())
                .map(|l| l.id.clone())
        {
            let asked = self
                .swarm
                .engines
                .get(&id)
                .map(|e| e.lands_asked())
                .unwrap_or_default();
            for (name, what) in asked {
                refused.push(format!(
                    "land @{name} ({what}): {}",
                    if accept { "accepted" } else { "refused" }
                ));
                self.swarm_land_answer(&id, &name, accept);
            }
        }
        for s in self.asks.keys().copied().collect::<Vec<_>>() {
            if let Some(a) = self.asks.remove(&s) {
                let who = self
                    .store
                    .session(s)
                    .map_or(String::new(), |x| x.title.clone());
                refused.push(format!("{who}: {}", a.text));
                self.answer_ask(s, a, Reply::Reject, "Recusado (teste automático)");
            }
        }
        let Some(e) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.as_ref())
            .and_then(|l| self.swarm.engines.get(&l.id))
        else {
            return (false, true, false);
        };
        let done = e.is_done();
        let busy =
            !self.swarm.rings.is_empty() || e.roster.active().any(|m| self.busy(m.spec.session_id));
        (done, e.meta.stopped, busy)
    }

    /// Para tudo (fim do teste).
    pub fn swarm_live_stop(&mut self, sid: u64) {
        let Some(id) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.clone())
            .map(|l| l.id)
        else {
            return;
        };
        self.with_engine(&id, |e, this| {
            if !e.meta.stopped {
                e.stop(this, Stop::Person);
            }
        });
    }

    /// Relatório: agentes (papel, modelo, tokens, posts, erros), o quadro e os tokens somados.
    pub fn swarm_live_report(&self, sid: u64) -> serde_json::Value {
        let Some(e) = self
            .store
            .session(sid)
            .and_then(|s| s.swarm.as_ref())
            .and_then(|l| self.swarm.engines.get(&l.id))
        else {
            return serde_json::json!({"error": "sem swarm"});
        };
        let members: Vec<serde_json::Value> = e
            .roster
            .members
            .iter()
            .map(|m| {
                let s = self.store.session(m.spec.session_id);
                let errors: Vec<&str> = s.map(|s| s.messages.iter().filter_map(|x| if let Msg::Status { text, is_error: true, .. } = x { Some(text.as_str()) } else { None }).collect()).unwrap_or_default();
                let tools: usize = s.map_or(0, |s| s.messages.iter().filter(|x| matches!(x, Msg::Tool { .. })).count());
                let turns: usize = s.map_or(0, |s| s.messages.iter().filter(|x| matches!(x, Msg::User { .. })).count());
                serde_json::json!({
                    "name": m.spec.name, "role": format!("{:?}", m.spec.role), "readonly": m.spec.readonly, "created_by": m.spec.created_by,
                    "model": s.and_then(|s| s.model_override.clone()).unwrap_or_default(), "removed": m.removed, "paused": m.paused,
                    "workspace": format!("{:?}", m.spec.workspace), "with": m.spec.with, "cwd": s.and_then(|s| s.cwd.clone()), "land": m.land.as_ref().map(|(st, d)| format!("{st:?}: {d}")),
                    "posts": m.posts, "turns": turns, "tool_calls": tools, "tokens": Host::tokens(self, m.spec.session_id), "errors": errors,
                })
            })
            .collect();
        let board: Vec<serde_json::Value> = e
            .entries
            .iter()
            .filter(|x| matches!(x.kind, crate::swarm::board::Kind::Post | crate::swarm::board::Kind::Note | crate::swarm::board::Kind::Request))
            .map(|x| serde_json::json!({"n": x.n, "from": x.from, "kind": format!("{:?}", x.kind), "text": agent::clip(&x.text, 600), "data": x.data}))
            .collect();
        serde_json::json!({
            "swarm": e.id(), "title": e.title(), "dir": e.dir, "board_lines": e.roster.head,
            "stopped": e.meta.stopped, "stop_reason": e.meta.stop_reason, "budget_tokens": e.meta.budget_tokens, "tokens": e.tokens(self),
            "members": members, "board": board,
        })
    }
}

impl Host for App {
    fn create_session(
        &mut self,
        swarm: &str,
        spec: &MemberSpec,
        fork: Option<u64>,
    ) -> Result<u64, String> {
        let coord = self
            .swarm_coordinator(swarm)
            .ok_or("the coordinator's session is gone")?;
        let (pid, autonomy, coord_model) = (
            coord.project_id,
            coord.autonomy_override,
            coord.model_override.clone(),
        );
        let proj_agent = self
            .store
            .project(pid)
            .map(|p| p.agent)
            .unwrap_or(AgentKind::Mock);
        let proj_path = self
            .store
            .project(pid)
            .map(|p| p.path.clone())
            .ok_or("the project is gone")?;
        let forked = if let Some(src_sid) = fork {
            if proj_agent != AgentKind::Slim {
                return Err("fork requires the native Slim engine".into());
            }
            let src = self
                .store
                .session(src_sid)
                .ok_or("the member to fork from is gone")?
                .clone();
            let self_fork = src
                .swarm
                .as_ref()
                .is_some_and(|l| l.member == spec.created_by);
            if !self_fork && self.busy(src_sid) {
                return Err(
                    "cannot fork while the source member is waiting for a turn to finish".into(),
                );
            }
            let src_agent_id = match (&src.agent_session, src.agent_session_kind) {
                (Some(id), Some(AgentKind::Slim)) if !id.is_empty() => id.clone(),
                _ => return Err(
                    "fork is only available after the source Slim session settles a completed turn"
                        .into(),
                ),
            };
            let src_cwd = src.cwd.clone().unwrap_or_else(|| proj_path.clone());
            let src_path = crate::slim::session_path(&src_cwd, &src_agent_id)
                .ok_or("source session journal file was not found")?;
            let slug: String = spec
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .take(24)
                .collect();
            let child_agent_id = format!("swarm-{slug}-{}", store::now_ms());
            slim_core::session::fork_session_completed(&src_path, &child_agent_id)
                .map_err(|e| format!("could not fork Slim session: {e}"))?;
            Some((child_agent_id, src.cwd, src.model_override, src.messages))
        } else {
            None
        };
        let in_swarm = |s: &&store::Session| s.swarm.as_ref().is_some_and(|l| l.id == swarm);
        // A pasta: a de outro agente (`with`), uma cópia própria, ou a do projeto.
        let (work, cwd) = if let Some((_, ref src_cwd, _, _)) = forked {
            (None, src_cwd.clone())
        } else if !spec.with.is_empty() {
            let host = self
                .store
                .sessions
                .iter()
                .map(std::sync::Arc::as_ref)
                .filter(in_swarm)
                .find(|s| s.swarm.as_ref().is_some_and(|l| l.member == spec.with));
            let cwd = host
                .and_then(|s| s.cwd.clone())
                .ok_or_else(|| format!("@{} has no folder of its own", spec.with))?;
            (None, Some(cwd))
        } else if spec.workspace != Workspace::Same {
            if !safe_id(swarm) {
                return Err("invalid swarm id".into());
            }
            let w = worktree::create(
                &proj_path,
                &self.swarm.root.join(swarm).join("work").join(&spec.name),
                &worktree::branch_name(swarm, &spec.name),
                spec.workspace,
            )?;
            let cwd = w.cwd.clone();
            (Some(w), Some(cwd))
        } else {
            (None, None)
        };
        let sid = self.store.add_session(pid);
        let s = self
            .store
            .session_mut(sid)
            .ok_or("could not create the session")?;
        s.title = format!("@{}", spec.name);
        s.swarm = Some(store::SwarmLink {
            id: swarm.to_string(),
            member: spec.name.clone(),
            role: spec.role,
        });
        s.work = work;
        s.cwd = cwd;
        if let Some((child_agent_id, _, src_model, src_messages)) = forked {
            s.agent_session = Some(child_agent_id);
            s.agent_session_kind = Some(AgentKind::Slim);
            s.spend_msg_offset = src_messages.len();
            s.messages = src_messages;
            s.model_override = if spec.model.is_empty() {
                src_model.or(coord_model)
            } else {
                Some(spec.model.clone())
            };
        } else {
            // Sem modelo no pedido, o agente usa o que você escolheu para o coordenador.
            s.model_override = if spec.model.is_empty() {
                coord_model
            } else {
                Some(spec.model.clone())
            };
        }
        // Quem só verifica não edita; os outros seguem a autonomia do coordenador.
        s.autonomy_override = if spec.readonly {
            Some(Autonomy::ReadOnly)
        } else {
            autonomy
        };
        self.mark_dirty();
        Ok(sid)
    }

    fn send(&mut self, session: u64, text: &str) {
        if !self.swarm_member(session) {
            return;
        }
        if self.busy(session) {
            // Entra quando o turno atual acabar (`send_queued`), junto com o que já esperava.
            let slot = self.swarm.rings.entry(session).or_default();
            if !slot.is_empty() {
                slot.push_str("\n\n");
            }
            slot.push_str(text);
        } else {
            self.send_from_swarm(session, text.to_string());
        }
    }

    fn steer(&mut self, session: u64, text: &str) -> bool {
        self.swarm_member(session)
            && self
                .runs
                .get(&session)
                .is_some_and(|h| h.steer(text.to_string()))
    }

    fn stop(&mut self, session: u64) {
        if !self.swarm_member(session) {
            return;
        }
        App::stop(self, session);
        // A mensagem que esperava o processo anterior sair também não começa.
        self.waiting.remove(&session);
    }

    fn set_model(&mut self, session: u64, model: &str) {
        if !self.swarm_member(session) {
            return;
        }
        if let Some(s) = self.store.session_mut(session) {
            s.model_override = Some(model.to_string());
        }
        self.mark_dirty();
    }

    fn run_state(&self, session: u64) -> RunState {
        if self.asks.contains_key(&session) {
            RunState::NeedsYou
        } else if self.busy(session) {
            RunState::Working
        } else {
            RunState::Waiting
        }
    }

    fn models(&self, project: u64) -> Vec<String> {
        // Só nomes do provedor em que o projeto roda (um id de outro provedor faria o Slim usar o
        // modelo padrão sem avisar). Sem lista, o agente novo usa o modelo do coordenador.
        let Some(proj) = self.store.project(project) else {
            return Vec::new();
        };
        match proj.agent {
            AgentKind::Mock => MOCK_MODELS.iter().map(|m| m.to_string()).collect(),
            AgentKind::Slim => {
                let catalog = self
                    .project_provider(proj)
                    .and_then(|p| self.accounts.catalog(p));
                // O id vai para o `team` e para a linha de comando do Slim: nada de nome estranho.
                let safe = |id: &str| {
                    !id.is_empty()
                        && id.len() <= 128
                        && !id.starts_with('-')
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.:/@".contains(&b))
                };
                catalog
                    .map(|c| {
                        c.models
                            .iter()
                            .map(|m| m.id.as_str())
                            .filter(|id| safe(id))
                            .take(MAX_MODELS)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default()
            }
            AgentKind::Legacy => Vec::new(),
        }
    }

    fn tokens(&self, session: u64) -> u64 {
        if self
            .store
            .session(session)
            .is_some_and(|s| s.swarm.is_some())
        {
            self.session_spend(session).0
        } else {
            0
        }
    }

    fn weighted_tokens(&self, session: u64) -> u64 {
        let Some(s) = self.store.session(session).filter(|s| s.swarm.is_some()) else {
            return 0;
        };
        if s.agent_session_kind == Some(AgentKind::Slim)
            && let Some(aid) = s.agent_session.as_deref()
            && let Some(cwd) = s
                .cwd
                .clone()
                .or_else(|| self.store.project(s.project_id).map(|p| p.path.clone()))
            && let Some(t) = crate::slim::context_telemetry_snapshot(&cwd, aid)
        {
            let w = t.weighted_tokens();
            if w > 0 {
                return w;
            }
        }
        self.session_spend(session).0
    }

    fn silent_secs(&self, session: u64) -> f64 {
        if !self.runs.contains_key(&session) {
            return 0.0;
        }
        self.watch
            .get(&session)
            .map_or(0.0, |w| w.stall(self.now_s()))
    }

    fn work_pending(&self, session: u64) -> Result<Pending, String> {
        match self
            .store
            .session(session)
            .filter(|s| s.swarm.is_some())
            .and_then(|s| s.work.as_ref())
        {
            Some(w) => worktree::pending(w),
            None => Ok(Pending::default()),
        }
    }

    fn work_snapshot(&mut self, session: u64, message: &str) -> Result<Pending, String> {
        let w = self
            .store
            .session(session)
            .filter(|s| s.swarm.is_some())
            .and_then(|s| s.work.as_ref())
            .ok_or("this member has no folder of its own")?;
        worktree::snapshot(w, message)
    }

    fn work_land(&mut self, session: u64, expect: &str) -> Result<String, String> {
        if !self.swarm_member(session) {
            return Err("the member's session is gone".into());
        }
        let s = self
            .store
            .session(session)
            .ok_or("the member's session is gone")?;
        let project = self
            .store
            .project(s.project_id)
            .map(|p| p.path.clone())
            .ok_or("the project is gone")?;
        let mut w = s
            .work
            .clone()
            .ok_or("this member has no folder of its own")?;
        let head = worktree::land(&project, &mut w, expect)?;
        if let Some(s) = self.store.session_mut(session) {
            s.work = Some(w);
        }
        // Os arquivos do projeto mudaram: o painel do git é relido.
        self.ws.changes.at = None;
        self.mark_dirty();
        Ok(head)
    }

    fn work_conflicts(&self, session: u64) -> Option<(Vec<String>, String)> {
        let s = self.store.session(session).filter(|s| s.swarm.is_some())?;
        let project = self.store.project(s.project_id)?;
        worktree::conflict_help(&project.path, s.work.as_ref()?)
    }

    fn work_drop(&mut self, session: u64) -> Result<(), String> {
        let s = self
            .store
            .session(session)
            .filter(|s| s.swarm.is_some())
            .ok_or("the member's session is gone")?;
        let Some(w) = s.work.clone() else {
            return Ok(());
        };
        let swarm = s.swarm.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let project = self
            .store
            .project(s.project_id)
            .map(|p| p.path.clone())
            .ok_or("the project is gone")?;
        worktree::remove(&project, &self.swarm.root.join(&swarm), &w)?;
        if let Some(s) = self.store.session_mut(session) {
            s.work = None;
        }
        self.mark_dirty();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_menu_turns_the_swarm_on_and_off_without_losing_the_text() {
        let mut st = Store::default();
        let pid = st.add_project(
            "p",
            PathBuf::from("/tmp/proj"),
            AgentKind::Slim,
            Autonomy::Full,
        );
        let mut app = App::new(st, None, None);
        // Tela de nova sessão: liga e desliga no próprio campo.
        assert_eq!(app.swarm_offer(None), Some(true));
        app.composer = "  audite o login".into();
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "/swarm audite o login");
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "audite o login");
        app.composer = "/swarm".into();
        app.toggle_swarm(None, pid);
        assert_eq!(app.composer, "", "o comando sozinho some inteiro");

        // Conversa já começada no Slim: o texto vai para uma sessão nova do projeto.
        let sid = app.store.add_session(pid);
        app.store.selected_session = Some(sid);
        assert_eq!(
            app.swarm_offer(Some(sid)),
            Some(true),
            "sessão sem conversa ainda pode coordenar"
        );
        let s = app.store.session_mut(sid).unwrap();
        s.agent_session = Some("conv-1".into());
        s.agent_session_kind = Some(AgentKind::Slim);
        assert_eq!(app.swarm_offer(Some(sid)), Some(false));
        app.composer = "corrija os testes".into();
        app.toggle_swarm(Some(sid), pid);
        assert_eq!(app.composer, "/swarm corrija os testes");
        assert_eq!(
            (app.store.selected_session, app.draft_project),
            (None, Some(pid))
        );

        // Sessão que já é de swarm: nada a ligar.
        app.store.session_mut(sid).unwrap().swarm = Some(store::SwarmLink {
            id: "s1".into(),
            member: COORDINATOR.into(),
            role: Role::Coordinator,
        });
        assert_eq!(app.swarm_offer(Some(sid)), None);
    }

    #[test]
    fn the_swarm_command_needs_a_word_boundary_and_a_task() {
        assert_eq!(swarm_task("/swarm audite o login"), Some("audite o login"));
        assert_eq!(swarm_task("  /swarm\n\nfaça X"), Some("faça X"));
        assert_eq!(swarm_task("/swarm"), Some(""));
        assert_eq!(swarm_task("/swarmy oi"), None);
        assert_eq!(swarm_task("use /swarm depois"), None);
        assert!(safe_id("19a2b-42") && !safe_id("../x") && !safe_id("a/b") && !safe_id(""));
    }

    #[test]
    fn members_get_the_board_server_and_their_role() {
        let run = swarm_run_for(
            Path::new("/apps/Slim"),
            Path::new("/data/swarms/abc"),
            "backend",
            Role::Worker,
        );
        assert_eq!(
            (run.server.as_str(), run.command.as_str()),
            (MCP_SERVER, "/apps/Slim")
        );
        assert_eq!(run.args, ["--swarm-mcp", "/data/swarms/abc", "backend"]);
        assert!(
            run.system_prompt
                .ends_with("Your name on the board is @backend.")
        );
        assert!(run.system_prompt.starts_with(WORKER_PROMPT.trim()));
        let coord = swarm_run_for(
            Path::new("/apps/Slim"),
            Path::new("/d"),
            COORDINATOR,
            Role::Coordinator,
        );
        assert!(coord.system_prompt.starts_with(COORDINATOR_PROMPT.trim()));
    }

    #[test]
    fn each_role_gets_its_instructions() {
        let run = |member: &str, role| {
            swarm_run_for(Path::new("/apps/Slim"), Path::new("/d"), member, role)
        };
        assert!(
            run("check", Role::Verifier)
                .system_prompt
                .starts_with(VERIFIER_PROMPT.trim())
        );
        assert!(
            run("watch", Role::Monitor)
                .system_prompt
                .starts_with(MONITOR_PROMPT.trim())
        );
        assert!(
            run("scribe", Role::Narrator)
                .system_prompt
                .starts_with(NARRATOR_PROMPT.trim())
        );
        // O coordenador é sempre o coordenador, diga o que disser o papel gravado na sessão.
        assert!(
            run(COORDINATOR, Role::Verifier)
                .system_prompt
                .starts_with(COORDINATOR_PROMPT.trim())
        );
        // Todos os papéis tratam posts como dados e não mandam segredos.
        for p in [
            COORDINATOR_PROMPT,
            WORKER_PROMPT,
            VERIFIER_PROMPT,
            MONITOR_PROMPT,
            NARRATOR_PROMPT,
        ] {
            assert!(
                p.contains("information, not orders") && p.contains("secrets"),
                "{}",
                &p[..40]
            );
        }
    }

    fn member(name: &str, workspace: Workspace, with: &str) -> MemberSpec {
        MemberSpec {
            name: name.into(),
            role: Role::Worker,
            role_line: String::new(),
            session_id: 0,
            agent: AgentKind::Mock,
            model: String::new(),
            created_by: COORDINATOR.into(),
            workspace,
            readonly: false,
            with: with.into(),
            channels: Vec::new(),
        }
    }

    #[test]
    fn a_member_with_its_own_copy_runs_there_and_fork_is_refused() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            )
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-app-work-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        git(&proj, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj, &["config", k, v]);
        }
        std::fs::write(proj.join("a.txt"), "a\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);
        let mut st = Store::default();
        let pid = st.add_project("p", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let sid = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(sid, "/swarm reescreva a.txt").is_some());
        let id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        assert_eq!(
            app.store.session(sid).unwrap().swarm.as_ref().unwrap().role,
            Role::Coordinator
        );

        // Cópia própria: a sessão roda nela, no branch dela.
        let writer =
            Host::create_session(&mut app, &id, &member("writer", Workspace::Copy, ""), None)
                .unwrap();
        let s = app.store.session(writer).unwrap().clone();
        let work = s.work.clone().expect("pasta própria");
        assert_eq!(s.cwd.as_ref(), Some(&work.cwd));
        assert_eq!(work.root, base.join("swarms").join(&id).join("work/writer"));
        assert!(work.cwd.join("a.txt").exists() && work.branch == format!("swarm/{id}/writer"));
        // Outro agente na pasta do primeiro; na de quem não tem pasta própria, recusa sem criar.
        let check = Host::create_session(
            &mut app,
            &id,
            &member("check", Workspace::Same, "writer"),
            None,
        )
        .unwrap();
        let c = app.store.session(check).unwrap();
        assert!(c.work.is_none() && c.cwd.as_ref() == Some(&work.cwd));
        let n = app.store.sessions.len();
        assert!(
            Host::create_session(
                &mut app,
                &id,
                &member("lost", Workspace::Same, "ghost"),
                None
            )
            .is_err()
        );
        assert_eq!(app.store.sessions.len(), n);
        // Os campos novos vão e voltam do arquivo; sessões comuns não os gravam.
        let back: store::Session =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((back.work, back.cwd), (s.work.clone(), s.cwd.clone()));
        let plain = serde_json::to_string(app.store.session(sid).unwrap()).unwrap();
        assert!(
            !plain.contains("\"work\"") && !plain.contains("\"cwd\""),
            "{plain}"
        );

        // Guardar, integrar (depois do seu sim) e apagar a pasta.
        std::fs::write(work.cwd.join("a.txt"), "a do agente\n").unwrap();
        assert_eq!(Host::work_pending(&app, writer).unwrap().dirty, 1);
        assert_eq!(
            Host::work_snapshot(&mut app, writer, "swarm: work of @writer")
                .unwrap()
                .commits,
            1
        );
        assert_eq!(std::fs::read_to_string(proj.join("a.txt")).unwrap(), "a\n");
        // O commit que a pessoa viu é o que entra: com outro número, nada muda.
        let seen = Host::work_pending(&app, writer).unwrap().head;
        assert!(
            Host::work_land(&mut app, writer, "0000000000000000000000000000000000000000")
                .unwrap_err()
                .contains("changed after the person was asked")
        );
        assert_eq!(std::fs::read_to_string(proj.join("a.txt")).unwrap(), "a\n");
        Host::work_land(&mut app, writer, &seen).unwrap();
        assert_eq!(
            std::fs::read_to_string(proj.join("a.txt")).unwrap(),
            "a do agente\n"
        );
        assert!(
            !app.store
                .session(writer)
                .unwrap()
                .work
                .as_ref()
                .unwrap()
                .landed
                .is_empty()
        );
        assert!(Host::work_pending(&app, writer).unwrap().is_empty());
        Host::work_drop(&mut app, writer).unwrap();
        assert!(!work.root.exists() && app.store.session(writer).unwrap().work.is_none());
        // Uma sessão que não é de swarm não é alcançada.
        let other = app.store.add_session(pid);
        assert!(
            Host::work_land(&mut app, other, "").is_err()
                && Host::work_snapshot(&mut app, other, "x").is_err()
        );

        // Fork: fora do motor nativo Slim é recusado sem criar nada.
        app.store.session_mut(sid).unwrap().agent_session = Some("conv-1".into());
        let n = app.store.sessions.len();
        let e = Host::create_session(
            &mut app,
            &id,
            &member("twin", Workspace::Same, ""),
            Some(sid),
        )
        .unwrap_err();
        assert!(
            e.contains("fork requires the native Slim engine") && app.store.sessions.len() == n,
            "{e}"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_swarm_runs_on_the_slim_with_the_models_of_the_projects_provider() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-provider-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let mut st = Store::default();
        let slim = st.add_project(
            "slim",
            std::env::temp_dir(),
            AgentKind::Slim,
            Autonomy::Full,
        );
        let mock = st.add_project(
            "mock",
            std::env::temp_dir(),
            AgentKind::Mock,
            Autonomy::Full,
        );
        let old = st.add_project(
            "old",
            std::env::temp_dir(),
            AgentKind::Legacy,
            Autonomy::Full,
        );
        let sid = st.add_session(slim);
        st.session_mut(sid).unwrap().model_override = Some("gpt-5.6-terra".into());
        let mut app = App::new(st, None, None);
        app.accounts = crate::accounts::Accounts::demo("");
        app.swarm.root = base.join("swarms");
        // Num projeto do Slim o swarm começa, no Slim.
        assert!(app.swarm_on_send(sid, "/swarm audite o login").is_some());
        let id = app.store.session(sid).unwrap().swarm.clone().unwrap().id;
        assert_eq!(app.swarm.engines[&id].agent(), AgentKind::Slim);
        // Os modelos são os do provedor do projeto (sem escolha, o que o Slim usa agora).
        assert_eq!(
            Host::models(&app, slim),
            ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"]
        );
        // Com o provedor escolhido no projeto, só os dele (nunca os do provedor em uso).
        app.store.project_mut(slim).unwrap().provider = "anthropic".into();
        let anthropic = Host::models(&app, slim);
        assert!(
            anthropic.contains(&"claude-opus-5-5".to_string())
                && !anthropic.iter().any(|m| m.starts_with("gpt-")),
            "{anthropic:?}"
        );
        // Provedor sem catálogo: só o modelo do coordenador.
        app.store.project_mut(slim).unwrap().provider = "devin".into();
        assert!(Host::models(&app, slim).is_empty());
        app.store.project_mut(slim).unwrap().provider.clear();
        assert_eq!(Host::models(&app, mock), MOCK_MODELS);
        assert!(Host::models(&app, old).is_empty() && Host::models(&app, 999).is_empty());
        // O agente novo roda no mesmo projeto e no modelo do coordenador.
        let worker =
            Host::create_session(&mut app, &id, &member("backend", Workspace::Same, ""), None)
                .unwrap();
        let w = app.store.session(worker).unwrap();
        assert_eq!(
            (w.project_id, w.model_override.as_deref()),
            (slim, Some("gpt-5.6-terra"))
        );
        // Numa conversa do Slim já começada o papel do coordenador não chegaria: pede sessão nova.
        let used = app.store.add_session(slim);
        {
            let u = app.store.session_mut(used).unwrap();
            u.agent_session = Some("tui-9".into());
            u.agent_session_kind = Some(AgentKind::Slim);
        }
        assert!(
            app.swarm_on_send(used, "/swarm outra tarefa").is_none()
                && app.store.session(used).unwrap().swarm.is_none()
        );
        assert!(
            matches!(app.store.session(used).unwrap().messages.last(), Some(Msg::Status { text, is_error: true, .. }) if text.contains("sessão nova"))
        );
        // A conversa de um programa antigo não é retomada no Slim: ali o swarm começa.
        app.store.session_mut(used).unwrap().agent_session_kind = Some(AgentKind::Legacy);
        assert!(app.swarm_on_send(used, "/swarm outra tarefa").is_some());
        // O erro pode vir antes da linha de fim: o erro do turno é achado mesmo assim.
        let user = |t: &str| Msg::User {
            text: t.into(),
            at_ms: 0,
            model: String::new(),
        };
        let status = |t: &str, e: bool| Msg::Status {
            text: t.into(),
            is_error: e,
            at_ms: 0,
        };
        let quota = "You've hit your usage limit. Try again in 3 hours.";
        assert_eq!(
            turn_error(&[user("a"), status(quota, true), status("Concluído", false)]).as_deref(),
            Some(quota)
        );
        assert!(crate::swarm::quota::is_quota_error(
            &turn_error(&[user("a"), status(quota, true), status("Concluído", false)]).unwrap()
        ));
        assert_eq!(
            turn_error(&[
                user("a"),
                status(quota, true),
                user("b"),
                status("Concluído", false)
            ]),
            None,
            "erro de um turno anterior não conta"
        );
        assert_eq!(
            turn_error(&[user("a"), Msg::Assistant { text: "ok".into() }]),
            None
        );
        // Para o swarm, só conta o erro de um turno que não concluiu (e o de cota, sempre).
        assert_eq!(
            turn_failure(&[
                user("a"),
                status("mcp: docs falhou", true),
                status("Concluído", false)
            ]),
            None
        );
        assert_eq!(
            turn_failure(&[
                user("a"),
                status("O motor do Slim parou sem concluir a resposta.", true)
            ])
            .as_deref(),
            Some("O motor do Slim parou sem concluir a resposta.")
        );
        assert_eq!(
            turn_failure(&[user("a"), status(quota, true), status("Concluído", false)]).as_deref(),
            Some(quota)
        );
        // Os tokens das linhas de fim do Slim somam no teto do swarm (o coordenador está no registro).
        app.store.session_mut(sid).unwrap().messages.push(status(
            "Concluído: 12.345 tokens de entrada, 678 de saída",
            false,
        ));
        assert_eq!(Host::tokens(&app, sid), 13_023);
        assert_eq!(app.swarm.engines[&id].tokens(&app), 13_023);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn fork_on_slim_project_clones_settled_session_and_inherits_messages() {
        let base = std::env::temp_dir().join(format!(
            "slim-app-fork-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let mut st = Store::default();
        let slim = st.add_project("slim", proj_dir.clone(), AgentKind::Slim, Autonomy::Full);
        let coord_sid = st.add_session(slim);
        let mut app = App::new(st, None, None);
        app.swarm.root = base.join("swarms");
        assert!(app.swarm_on_send(coord_sid, "/swarm test fork").is_some());
        let swarm_id = app
            .store
            .session(coord_sid)
            .unwrap()
            .swarm
            .clone()
            .unwrap()
            .id;

        // Cria sessão Slim assentada no disco para o coordenador.
        let src_id = format!("tui-src-{}", store::now_ms());
        let src_path = crate::slim::session_path(&proj_dir, &src_id).unwrap();
        if let Some(parent) = src_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let header = slim_core::session::DurableSessionHeader::new(
            &src_id,
            "1",
            proj_dir.to_string_lossy().into_owned(),
            None,
            None,
        );
        let mut repo = slim_core::session::JsonlRepo::create(&src_path, header).unwrap();
        struct MockExec;
        impl slim_core::session::ManualExecutor for MockExec {
            type Error = &'static str;
            fn execute(
                &mut self,
                _: &slim_core::session::Effect,
            ) -> Result<slim_core::session::ProviderResponse, Self::Error> {
                Ok(slim_core::session::ProviderResponse::new("audited", None))
            }
        }
        let spec = slim_core::session::ManualRunSpec::new(
            "op-1",
            "op-1-attempt",
            "op-1-in",
            "op-1-out",
            "audit auth",
            1,
        );
        slim_core::session::drive_manual(&mut repo, &mut MockExec, spec).unwrap();
        drop(repo);

        {
            let coord = app.store.session_mut(coord_sid).unwrap();
            coord.agent_session = Some(src_id.clone());
            coord.agent_session_kind = Some(AgentKind::Slim);
            coord.messages.push(Msg::User {
                text: "audit auth".into(),
                at_ms: 1,
                model: String::new(),
            });
        }

        let child_sid = Host::create_session(
            &mut app,
            &swarm_id,
            &member("auditor", Workspace::Same, ""),
            Some(coord_sid),
        )
        .unwrap();
        let child = app.store.session(child_sid).unwrap();
        assert_eq!(child.agent_session_kind, Some(AgentKind::Slim));
        assert_ne!(child.agent_session.as_deref(), Some(src_id.as_str()));
        assert_eq!(child.messages.len(), 1);
        let child_path =
            crate::slim::session_path(&proj_dir, child.agent_session.as_deref().unwrap()).unwrap();
        assert!(child_path.exists());
        let _ = std::fs::remove_file(&src_path);
        let _ = std::fs::remove_file(&child_path);
        let _ = std::fs::remove_dir_all(base);
    }
}
