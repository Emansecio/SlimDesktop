//! Sessões isoladas em `git worktree` fora do Swarm (lanes).
//! Permite trabalhar em paralelo no mesmo projeto sem misturar alterações no checkout principal,
//! com previsão não-destrutiva de integração (`git merge-tree`) e descarte seguro.

use super::*;
use crate::swarm::roster::Workspace;
use crate::swarm::worktree::{self, MergeForecast};

/// Intervalo mínimo para revalidar a previsão de merge quando o cartão está visível.
const FORECAST_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
enum ForecastState {
    Loading,
    Ready(MergeForecast),
    Error(String),
}

struct ForecastEntry {
    stamp: u64,
    at: Instant,
    state: ForecastState,
}

type ForecastMsg = (u64, u64, u64, Result<MergeForecast, String>);

#[derive(Default)]
pub(super) struct LaneUiState {
    forecasts: HashMap<u64, ForecastEntry>,
    ch: bg::BgQueue<ForecastMsg>,
    in_flight: HashSet<(u64, u64)>,
    next_seq: u64,
    latest_seq: HashMap<u64, u64>,
    /// Confirmação em 2 cliques para descartar a sessão isolada.
    discard_confirm: Option<u64>,
    /// Cache curto de `git_status` por diretório do projeto (evita `git` repetido na thread de UI).
    dirty_cache: Option<(PathBuf, Instant, bool)>,
    #[cfg(test)]
    pub(super) root: Option<PathBuf>,
}

fn short_branch(branch: &str) -> &str {
    branch.strip_prefix("slim/").unwrap_or(branch)
}

fn forecast_stamp(
    rev: u64,
    changes_len: Option<usize>,
    landed: &str,
    branch: &str,
    busy: bool,
) -> u64 {
    crate::util::hash_of(&(rev, changes_len, landed, branch, busy))
}

fn lane_btn(ui: &mut Ui, p: &Palette, enabled: bool, label: &str, kind: Kind, tip: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| btn_sm(ui, label, kind, p))
        .inner
        .on_hover_text(tip)
        .clicked()
}

fn forecast_status(state: &ForecastState, p: &Palette) -> (String, Color32, Option<String>) {
    match state {
        ForecastState::Loading => ("Verificando integração…".into(), p.text3, None),
        ForecastState::Ready(MergeForecast::Clean { commits: 0, files }) => (
            format!(
                "Integra limpo ({} sem commit)",
                plural(*files, "arquivo", "arquivos")
            ),
            p.success,
            None,
        ),
        ForecastState::Ready(MergeForecast::Clean { commits, files }) => (
            format!(
                "Integra limpo ({}, {})",
                plural(*commits, "commit", "commits"),
                plural(*files, "arquivo", "arquivos")
            ),
            p.success,
            None,
        ),
        ForecastState::Ready(MergeForecast::Conflict { files }) if files.is_empty() => {
            ("Conflito ao integrar".into(), p.danger, None)
        }
        ForecastState::Ready(MergeForecast::Conflict { files }) => {
            let extra = if files.len() > 2 {
                format!(" +{}", files.len() - 2)
            } else {
                String::new()
            };
            let head = files
                .iter()
                .take(2)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            (
                format!("Conflito em {head}{extra}"),
                p.danger,
                Some(files.join("\n")),
            )
        }
        ForecastState::Ready(MergeForecast::NothingToLand) => {
            ("Sem alterações para integrar".into(), p.text3, None)
        }
        ForecastState::Ready(MergeForecast::Busy(what)) => {
            (format!("Checkout ocupado ({what})"), p.warning, None)
        }
        ForecastState::Error(e) => (format!("Verificação indisponível: {e}"), p.text3, None),
    }
}

impl App {
    /// Pasta raiz onde ficam os worktrees das sessões isoladas fora de swarm.
    pub(super) fn lanes_root(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(root) = &self.lanes.root {
            return root.clone();
        }
        store::data_dir().join("lanes")
    }

    /// Drena resultados prontos de `forecast_merge` em segundo plano.
    pub(super) fn poll_lanes(&mut self) {
        for (sid, stamp, seq, res) in self.lanes.ch.drain() {
            self.lanes.in_flight.remove(&(sid, stamp));
            if self.lanes.latest_seq.get(&sid).copied() != Some(seq) {
                continue;
            }
            let state = match res {
                Ok(f) => ForecastState::Ready(f),
                Err(e) => ForecastState::Error(e),
            };
            self.lanes.forecasts.insert(
                sid,
                ForecastEntry {
                    stamp,
                    at: Instant::now(),
                    state,
                },
            );
        }
    }

    pub(super) fn lanes_busy(&self) -> bool {
        !self.lanes.in_flight.is_empty()
    }

    fn clear_lane_forecast(&mut self, sid: u64) {
        self.lanes.forecasts.remove(&sid);
        self.lanes.latest_seq.remove(&sid);
        self.lanes.in_flight.retain(|(s, _)| *s != sid);
    }

    /// Cria um worktree isolado para uma sessão já existente e aponta `s.work` e `s.cwd` para ele.
    pub(super) fn attach_lane_worktree(
        &mut self,
        sid: u64,
        slug_hint: &str,
    ) -> Result<String, String> {
        let pid = self
            .store
            .session(sid)
            .map(|s| s.project_id)
            .ok_or_else(|| "sessão não encontrada".to_string())?;
        let proj_path = self
            .store
            .project(pid)
            .map(|p| p.path.clone())
            .ok_or_else(|| "projeto não encontrado".to_string())?;
        let branch = worktree::lane_branch(slug_hint, sid);
        let root = self.lanes_root();
        let mut dest = root.join(format!("s-{sid}"));
        if dest.exists() {
            dest = root.join(format!("s-{sid}-{}", store::now_ms()));
        }
        let work = worktree::create(&proj_path, &dest, &branch, Workspace::Copy)?;
        let cwd = work.cwd.clone();
        if let Some(s) = self.store.session_mut(sid) {
            s.work = Some(work);
            s.cwd = Some(cwd);
        }
        self.clear_lane_forecast(sid);
        self.reset_ws_for_lane_switch(sid);
        self.mark_dirty();
        Ok(branch)
    }

    fn reset_ws_for_lane_switch(&mut self, sid: u64) {
        if self.store.selected_session == Some(sid) {
            self.ws.changes.at = None;
            self.ws.changes.loaded = false;
            self.ws.changes.changes = None;
            self.ws.changes.changed.clear();
            self.ws.changes.changed_dirs.clear();
            self.ws.changes.rx.clear();
            self.ws.diff.file = None;
            self.ws.diff.diff = Ok(workspace::Diff::default());
            self.ws.tree.dir_cache.clear();
            self.ws.tree.all_files_stale = true;
            self.ws.preview.reload_at = None;
        }
    }

    /// Ação manual "Nova sessão isolada (worktree)": cria a sessão já em worktree próprio e a abre.
    pub(super) fn create_lane_session(&mut self, pid: u64) {
        if self.store.project(pid).is_none() {
            self.toast_error("Projeto não encontrado.");
            return;
        }
        let sid = self.store.add_session(pid);
        match self.attach_lane_worktree(sid, "sessao") {
            Ok(branch) => {
                self.select_session(sid);
                self.toast_with(
                    format!("Sessão isolada criada ({}).", short_branch(&branch)),
                    ToastIcon::Ok,
                    None,
                );
            }
            Err(e) => {
                self.store.remove_session(sid);
                self.toast_error(format!("Não consegui criar sessão isolada: {e}"));
            }
        }
    }

    /// Se `settings.auto_lanes` estiver ativo e a sessão nova (sem swarm, sem worktree e sem
    /// mensagens) for enviada com outra sessão trabalhando ou com alterações sem commit no projeto,
    /// cria um worktree isolado automaticamente antes de iniciar a execução.
    pub(super) fn maybe_auto_lane(&mut self, sid: u64, prompt: &str) {
        if !self.store.settings.auto_lanes || super::swarm::swarm_task(prompt).is_some() {
            return;
        }
        let Some((pid, eligible)) = self.store.session(sid).map(|s| {
            (
                s.project_id,
                s.swarm.is_none() && s.work.is_none() && s.messages.is_empty(),
            )
        }) else {
            return;
        };
        if !eligible {
            return;
        }
        // Conversas iniciadas em Só leitura ou Planejar não editam arquivos e ficam livres
        // para evoluir para `/swarm` no mesmo chat.
        if matches!(
            self.effective_autonomy(Some(sid), pid),
            Autonomy::ReadOnly | Autonomy::Plan
        ) {
            return;
        }
        let Some(proj_path) = self.store.project(pid).map(|p| p.path.clone()) else {
            return;
        };
        let other_busy =
            self.store.sessions.iter().any(|o| {
                o.id != sid && o.project_id == pid && o.swarm.is_none() && self.busy(o.id)
            });
        let has_uncommitted = if other_busy {
            false
        } else if self.ws.dir.as_deref() == Some(proj_path.as_path()) && self.ws.changes.loaded {
            self.ws
                .changes
                .changes
                .as_ref()
                .is_some_and(|c| !c.is_empty())
        } else if let Some((dir, at, dirty)) = &self.lanes.dirty_cache
            && dir == &proj_path
            && at.elapsed() < Duration::from_secs(3)
        {
            *dirty
        } else {
            let dirty = workspace::git_status(&proj_path).is_some_and(|c| !c.is_empty());
            self.lanes.dirty_cache = Some((proj_path.clone(), Instant::now(), dirty));
            dirty
        };
        if !other_busy && !has_uncommitted {
            return;
        }
        if let Ok(branch) = self.attach_lane_worktree(sid, prompt) {
            self.toast_with(
                format!("Sessão isolada criada ({}).", short_branch(&branch)),
                ToastIcon::Info,
                None,
            );
        }
    }

    /// Pasta efetiva exibida no painel lateral do projeto (arquivos, mudanças, diff e terminal):
    /// usa o worktree da sessão selecionada quando pertence a este projeto.
    pub(super) fn active_workspace_dir(&self, proj: &Project) -> PathBuf {
        if let Some(sid) = self.store.selected_session
            && let Some(s) = self.store.session(sid)
            && s.project_id == proj.id
            && (s.swarm.is_some() || s.work.is_some())
            && let Some(cwd) = &s.cwd
        {
            return cwd.clone();
        }
        proj.path.clone()
    }

    /// Selo discreto `⎇ <branch>` no cabeçalho quando a sessão roda em worktree isolado.
    pub(super) fn lane_header_badge(&self, ui: &mut Ui, sid: u64) {
        let Some(w) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_none())
            .and_then(|s| s.work.as_ref())
        else {
            return;
        };
        let p = self.theme.palette;
        let label = format!("⎇ {}", elide_chars(short_branch(&w.branch), 22));
        let resp = egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::RADIUS_S))
            .inner_margin(Margin::symmetric(7, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(label)
                        .font(FontId::monospace(theme::MONO_SMALL))
                        .color(p.text2),
                );
            })
            .response;
        resp.on_hover_text(format!(
            "Sessão isolada (worktree)\nBranch: {}\nPasta: {}",
            w.branch,
            agent::short_path(&w.cwd)
        ));
    }

    fn session_lane_work(&self, sid: u64) -> Option<crate::swarm::worktree::Work> {
        self.store
            .session(sid)
            .filter(|s| s.swarm.is_none())
            .and_then(|s| s.work.clone())
    }

    /// Cartão compacto no topo da aba Mudanças com status de integração, botão "Integrar"
    /// e confirmação em 2 cliques para "Descartar".
    pub(super) fn lane_changes_banner(&mut self, ui: &mut Ui, sid: u64, proj: &Project) {
        self.poll_lanes();
        let Some((w, rev)) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_none() && s.project_id == proj.id)
            .and_then(|s| s.work.clone().map(|w| (w, s.rev)))
        else {
            return;
        };
        let busy = self.busy(sid);
        let stamp = forecast_stamp(
            rev,
            self.ws.changes.changes.as_ref().map(|c| c.len()),
            &w.landed,
            &w.branch,
            busy,
        );
        let needs_refresh = self
            .lanes
            .forecasts
            .get(&sid)
            .is_none_or(|e| e.stamp != stamp || e.at.elapsed() >= FORECAST_TTL);
        if needs_refresh && !self.lanes.in_flight.contains(&(sid, stamp)) {
            self.lanes.next_seq = self.lanes.next_seq.wrapping_add(1);
            let seq = self.lanes.next_seq;
            self.lanes.latest_seq.insert(sid, seq);
            self.lanes.in_flight.insert((sid, stamp));
            self.lanes.forecasts.entry(sid).or_insert(ForecastEntry {
                stamp,
                at: Instant::now(),
                state: ForecastState::Loading,
            });
            let proj_path = proj.path.clone();
            let w_bg = w.clone();
            if let Err(err) = self.lanes.ch.spawn_wake("lane-forecast", move || {
                (sid, stamp, seq, worktree::forecast_merge(&proj_path, &w_bg))
            }) {
                self.lanes.in_flight.remove(&(sid, stamp));
                self.lanes.forecasts.insert(
                    sid,
                    ForecastEntry {
                        stamp,
                        at: Instant::now(),
                        state: ForecastState::Error(format!("Falha ao prever merge: {err}")),
                    },
                );
            }
        }

        let p = self.theme.palette;
        let state = self
            .lanes
            .forecasts
            .get(&sid)
            .map(|e| e.state.clone())
            .unwrap_or(ForecastState::Loading);
        let confirm = self.lanes.discard_confirm == Some(sid);
        let (status, tone, tip) = forecast_status(&state, &p);
        let can_integrate = !busy
            && !matches!(
                state,
                ForecastState::Ready(
                    MergeForecast::NothingToLand
                        | MergeForecast::Conflict { .. }
                        | MergeForecast::Busy(_)
                )
            );

        let (mut do_integrate, mut do_discard_ask) = (false, false);
        let (mut do_discard_confirm, mut do_discard_cancel) = (false, false);

        // Uma linha só: o branch e o que a previsão diz à esquerda (cortado se faltar largura), as
        // ações à direita. Confirmando o descarte, "Integrar" dá lugar a "Confirmar" e "Cancelar".
        egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::RADIUS_S))
            .inner_margin(Margin {
                left: 8,
                right: 4,
                top: 4,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT_SM),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                        if confirm {
                            do_discard_cancel = btn_sm(ui, "Cancelar", Kind::Quiet, &p).clicked();
                            do_discard_confirm = lane_btn(
                                ui,
                                &p,
                                !busy,
                                "Confirmar descarte",
                                Kind::Danger,
                                "Remove o worktree isolado e volta para a pasta principal do projeto.",
                            );
                        } else {
                            let disc_tip = if busy {
                                "Aguarde o agente terminar antes de descartar."
                            } else {
                                "Descartar esta sessão isolada (pede confirmação)."
                            };
                            do_discard_ask =
                                lane_btn(ui, &p, !busy, "Descartar", Kind::Secondary, disc_tip);
                            let integrate_tip = if busy {
                                "Aguarde o agente terminar antes de integrar."
                            } else if matches!(
                                state,
                                ForecastState::Ready(MergeForecast::Conflict { .. })
                            ) {
                                "Resolva os conflitos antes de integrar ao checkout principal."
                            } else if matches!(
                                state,
                                ForecastState::Ready(MergeForecast::NothingToLand)
                            ) {
                                "Ainda não há alterações nesta sessão isolada."
                            } else {
                                "Faz snapshot, integra ao checkout principal e remove o worktree."
                            };
                            do_integrate = lane_btn(
                                ui,
                                &p,
                                can_integrate,
                                "Integrar",
                                Kind::Primary,
                                integrate_tip,
                            );
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                            ui.label(
                                RichText::new(format!(
                                    "⎇ {}",
                                    elide_chars(short_branch(&w.branch), 28)
                                ))
                                .font(FontId::monospace(theme::MONO_SMALL))
                                .color(p.ink),
                            );
                            if matches!(state, ForecastState::Loading) {
                                spinner_inline(ui, &p);
                            }
                            let said = ui.add(
                                egui::Label::new(
                                    RichText::new(status).size(theme::FS_CAPTION).color(tone),
                                )
                                .truncate(),
                            );
                            if let Some(tip) = tip {
                                said.on_hover_text(tip);
                            }
                        });
                    },
                );
            });
        ui.add_space(theme::SPACE_S);

        if do_discard_ask {
            self.lanes.discard_confirm = Some(sid);
        } else if do_discard_cancel {
            self.lanes.discard_confirm = None;
        } else if do_discard_confirm {
            self.discard_lane(sid, proj);
        } else if do_integrate {
            self.integrate_lane(sid, proj);
        }
    }

    fn finish_lane_removal(
        &mut self,
        sid: u64,
        proj: &Project,
        w: &crate::swarm::worktree::Work,
    ) -> Option<String> {
        let root = self.lanes_root();
        let err = worktree::remove_under(&proj.path, &root, w).err();
        self.clear_lane_session(sid);
        err
    }

    fn close_lane_engine(&self, sid: u64, cwd: &Path) {
        let key = self
            .store
            .session(sid)
            .and_then(|s| s.agent_session.clone())
            .unwrap_or_else(|| format!("__local_{sid}"));
        crate::slim::close_engine(cwd, &key);
    }

    fn lane_has_active_work(&self, sid: u64, cwd: &Path) -> bool {
        if self.busy(sid) {
            return true;
        }
        let pulse = self.subagent_pulse(sid);
        if pulse.live > 0 || pulse.paused > 0 {
            return true;
        }
        let key = self
            .store
            .session(sid)
            .and_then(|s| s.agent_session.clone())
            .unwrap_or_else(|| format!("__local_{sid}"));
        let p = crate::slim::subagents_pulse(cwd, &key);
        p.live > 0 || p.paused > 0
    }

    fn integrate_lane(&mut self, sid: u64, proj: &Project) {
        let Some(mut w) = self.session_lane_work(sid) else {
            return;
        };
        if self.lane_has_active_work(sid, &w.cwd) {
            self.toast(
                "Há execução ou subagentes ativos nesta sessão isolada. Aguarde ou cancele antes de integrar.",
            );
            return;
        }
        self.lanes.discard_confirm = None;
        self.close_lane_engine(sid, &w.cwd);
        let snap = match worktree::snapshot(&w, &format!("Slim: integrar {}", w.branch)) {
            Ok(p) => p,
            Err(e) => {
                self.toast_error(format!("Não consegui preparar alterações da sessão: {e}"));
                return;
            }
        };
        if snap.commits == 0 {
            self.toast("Não há alterações para integrar.");
            return;
        }
        let head = match worktree::land(&proj.path, &mut w, &snap.head) {
            Ok(h) => h,
            Err(e) => {
                self.clear_lane_forecast(sid);
                self.toast_error(format!("Não consegui integrar: {e}"));
                return;
            }
        };
        match self.finish_lane_removal(sid, proj, &w) {
            None => self.toast_with(
                format!("Alterações integradas ao projeto ({head})."),
                ToastIcon::Ok,
                None,
            ),
            Some(e) => self.toast(format!(
                "Integrado ({head}), mas não removi a pasta temporária: {e}"
            )),
        }
    }

    fn discard_lane(&mut self, sid: u64, proj: &Project) {
        self.lanes.discard_confirm = None;
        let Some(w) = self.session_lane_work(sid) else {
            return;
        };
        if self.lane_has_active_work(sid, &w.cwd) {
            self.toast(
                "Há execução ou subagentes ativos nesta sessão isolada. Aguarde ou cancele antes de descartar.",
            );
            return;
        }
        self.close_lane_engine(sid, &w.cwd);
        match self.finish_lane_removal(sid, proj, &w) {
            None => self.toast_with(
                "Sessão isolada descartada; voltando à pasta do projeto.",
                ToastIcon::Ok,
                None,
            ),
            Some(e) => self.toast_error(format!(
                "Sessão voltou à pasta do projeto, mas não consegui remover o worktree: {e}"
            )),
        }
    }

    /// Limpa o vínculo de worktree e sessão do agente ao encerrar uma sessão isolada.
    pub(super) fn clear_lane_session(&mut self, sid: u64) {
        if self.lanes.discard_confirm == Some(sid) {
            self.lanes.discard_confirm = None;
        }
        if let Some(s) = self.store.session_mut(sid) {
            s.work = None;
            s.cwd = None;
            s.agent_session = None;
            s.agent_session_kind = None;
        }
        self.recover.remove(&sid);
        self.clear_lane_forecast(sid);
        self.reset_ws_for_lane_switch(sid);
        self.mark_dirty();
    }

    /// Limpa o worktree isolado de uma sessão quando ela é apagada (`DeleteSession`).
    pub(super) fn cleanup_session_lane(&mut self, sid: u64) {
        self.clear_lane_forecast(sid);
        if self.lanes.discard_confirm == Some(sid) {
            self.lanes.discard_confirm = None;
        }
        let Some((w, pid)) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_none())
            .and_then(|s| s.work.clone().map(|w| (w, s.project_id)))
        else {
            return;
        };
        if let Some(proj_path) = self.store.project(pid).map(|p| p.path.clone()) {
            let root = self.lanes_root();
            let _ = worktree::remove_under(&proj_path, &root, &w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::worktree::Work;

    #[test]
    fn short_branch_strips_slim_prefix() {
        assert_eq!(short_branch("slim/fix-login-42"), "fix-login-42");
        assert_eq!(short_branch("main"), "main");
    }

    #[test]
    fn active_workspace_dir_uses_selected_lane_cwd_when_in_same_project() {
        let mut st = Store::default();
        let pid = st.add_project(
            "App",
            PathBuf::from("/tmp/proj"),
            AgentKind::Slim,
            Autonomy::Edit,
        );
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        let proj = app.store.project(pid).unwrap().clone();
        assert_eq!(app.active_workspace_dir(&proj), PathBuf::from("/tmp/proj"));

        {
            let s = app.store.session_mut(sid).unwrap();
            s.cwd = Some(PathBuf::from("/tmp/lanes/s-2"));
            s.work = Some(Work {
                kind: Workspace::Copy,
                root: PathBuf::from("/tmp/lanes/s-2"),
                cwd: PathBuf::from("/tmp/lanes/s-2"),
                branch: "slim/sessao-2".into(),
                base: "deadbeef".into(),
                landed: String::new(),
            });
        }
        assert_eq!(
            app.active_workspace_dir(&proj),
            PathBuf::from("/tmp/lanes/s-2")
        );
    }

    #[test]
    fn active_workspace_dir_uses_swarm_guest_or_fork_cwd_without_work_handle() {
        let mut st = Store::default();
        let pid = st.add_project(
            "App",
            PathBuf::from("/tmp/proj"),
            AgentKind::Slim,
            Autonomy::Edit,
        );
        let guest = st.add_session(pid);
        let wt_dir = PathBuf::from("/tmp/swarms/sw-1/work/owner");
        {
            let s = st.session_mut(guest).unwrap();
            s.swarm = Some(store::SwarmLink::new(
                "sw-1",
                "reviewer",
                crate::swarm::roster::Role::Worker,
            ));
            s.work = None;
            s.cwd = Some(wt_dir.clone());
        }
        st.selected_session = Some(guest);
        let mut app = App::new(st, None, None);
        let proj = app.store.project(pid).unwrap().clone();
        assert_eq!(app.active_workspace_dir(&proj), wt_dir);

        // Quando `cwd` é limpo (ex.: após `work_drop`), volta para a pasta do projeto.
        app.store.session_mut(guest).unwrap().cwd = None;
        assert_eq!(app.active_workspace_dir(&proj), PathBuf::from("/tmp/proj"));
    }

    #[test]
    fn maybe_auto_lane_skips_swarm_commands_and_isolates_normal_messages() {
        struct CleanDir(PathBuf);
        impl Drop for CleanDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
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
            );
        };
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "slim-auto-lane-swarm-{}-{}",
            std::process::id(),
            store::now_ms()
        ));
        let _guard = CleanDir(base.clone());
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
        std::fs::write(proj.join("a.txt"), "seed\n").unwrap();
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "seed"]);
        // Dirty working tree triggers `settings.auto_lanes` on eligible fresh sessions.
        std::fs::write(proj.join("a.txt"), "dirty\n").unwrap();

        let mut st = Store::default();
        st.settings.auto_lanes = true;
        let pid = st.add_project("App", proj.clone(), AgentKind::Mock, Autonomy::Edit);
        let s1 = st.add_session(pid);
        let s2 = st.add_session(pid);
        let s3 = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.lanes.root = Some(base.join("lanes"));
        app.swarm.root = base.join("swarms");

        // 1. Empty `/swarm` must not leak an auto-lane worktree.
        app.send(s1, "/swarm".into());
        let sess1 = app.store.session(s1).unwrap();
        assert!(sess1.work.is_none());
        assert!(sess1.cwd.is_none());
        assert!(sess1.swarm.is_none());

        // 2. Valid `/swarm <task>` must become a coordinator in `proj`, without a lane worktree.
        app.send(s2, "/swarm audite o repo".into());
        {
            let sess2 = app.store.session(s2).unwrap();
            assert!(sess2.swarm.is_some());
            assert!(sess2.work.is_none());
            assert!(sess2.cwd.is_none());
            assert_eq!(app.run_cwd(sess2), Some(proj.clone()));
        }
        app.drop_runs(s2);

        // 4. Plan and ReadOnly sessions must NOT spawn isolated auto-lane worktrees.
        let s_plan = app.store.add_session(pid);
        app.store.session_mut(s_plan).unwrap().autonomy_override = Some(Autonomy::Plan);
        app.send(s_plan, "discuta a arquitetura".into());
        assert!(app.store.session(s_plan).unwrap().work.is_none());
        app.drop_runs(s_plan);

        let s_ro = app.store.add_session(pid);
        app.store.session_mut(s_ro).unwrap().autonomy_override = Some(Autonomy::ReadOnly);
        app.send(s_ro, "explique o repo".into());
        assert!(app.store.session(s_ro).unwrap().work.is_none());
        app.drop_runs(s_ro);

        // 3. Normal first message still triggers auto-lane and cleans up cleanly.
        app.send(s3, "oi".into());
        let work_root = {
            let sess3 = app.store.session(s3).unwrap();
            assert!(sess3.swarm.is_none());
            let w = sess3.work.as_ref().expect("auto-lane worktree created");
            assert_eq!(sess3.cwd.as_ref(), Some(&w.cwd));
            assert!(w.root.starts_with(base.join("lanes")));
            assert!(w.root.exists());
            w.root.clone()
        };
        app.drop_runs(s3);
        app.cleanup_session_lane(s3);
        assert!(!work_root.exists());
    }

    #[test]
    fn integrate_and_discard_lane_clear_agent_session_and_recover() {
        let dir = crate::util::TestDir::new("lane-clear-agent-session");
        let git = |cwd: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(cwd)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            );
        };
        let proj_dir = dir.path().join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        git(&proj_dir, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj_dir, &["config", k, v]);
        }
        std::fs::write(proj_dir.join("a.txt"), "seed\n").unwrap();
        git(&proj_dir, &["add", "-A"]);
        git(&proj_dir, &["commit", "-q", "-m", "seed"]);

        let mut st = Store::default();
        let pid = st.add_project("App", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let s1 = st.add_session(pid);
        let s2 = st.add_session(pid);
        let mut app = App::new(st, None, None);
        app.lanes.root = Some(dir.path().join("lanes"));
        app.accounts.connected[crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] =
            true;
        app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
        app.accounts.offline = false;

        app.attach_lane_worktree(s1, "integra").unwrap();
        app.attach_lane_worktree(s2, "descarta").unwrap();
        for (sid, sess_id) in [(s1, "lane-sess-1"), (s2, "lane-sess-2")] {
            let s = app.store.session_mut(sid).unwrap();
            s.agent_session = Some(sess_id.into());
            s.agent_session_kind = Some(AgentKind::Slim);
            app.recover.insert(
                sid,
                Recover {
                    kind: crate::slim::Recovery::Repair,
                    resend: Some("oi".into()),
                    confirm: false,
                    rx: bg::BgSlot::default(),
                },
            );
        }

        let w1_cwd = app.store.session(s1).unwrap().cwd.clone().unwrap();
        std::fs::write(w1_cwd.join("b.txt"), "change\n").unwrap();
        git(&w1_cwd, &["add", "-A"]);
        git(&w1_cwd, &["commit", "-q", "-m", "lane work"]);

        let proj = app.store.project(pid).unwrap().clone();
        app.integrate_lane(s1, &proj);
        app.discard_lane(s2, &proj);

        for sid in [s1, s2] {
            let s = app.store.session(sid).unwrap();
            assert!(s.work.is_none(), "lane work should be cleared for {sid}");
            assert!(s.cwd.is_none(), "lane cwd should be cleared for {sid}");
            assert!(
                s.agent_session.is_none(),
                "agent_session should be cleared for {sid}"
            );
            assert!(
                s.agent_session_kind.is_none(),
                "agent_session_kind should be cleared for {sid}"
            );
            assert!(app.slim_session(sid).is_none());
            assert!(!app.recover.contains_key(&sid));

            let pre = app.prewarm_request(sid).expect("prewarm_request");
            assert_eq!(pre.cwd, proj.path);
            assert!(pre.resume.is_none());

            let req = app
                .run_request(sid, "follow-up".into())
                .expect("run_request");
            assert_eq!(req.cwd, proj.path);
            assert!(req.resume.is_none());
        }
    }

    #[test]
    fn reset_ws_for_lane_switch_clears_stale_changes_and_rx() {
        let dir = crate::util::TestDir::new("lane-switch-clears-changes");
        let git = |cwd: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(cwd)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            );
        };
        let proj_dir = dir.path().join("proj");
        std::fs::create_dir_all(proj_dir.join("src")).unwrap();
        git(&proj_dir, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj_dir, &["config", k, v]);
        }
        std::fs::write(proj_dir.join("src/a.rs"), "pub fn a() {}\n").unwrap();
        git(&proj_dir, &["add", "-A"]);
        git(&proj_dir, &["commit", "-q", "-m", "seed"]);
        std::fs::write(proj_dir.join("src/a.rs"), "pub fn a() { let _ = 1; }\n").unwrap();

        let mut st = Store::default();
        st.settings.show_workspace = false;
        let pid = st.add_project("App", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        app.lanes.root = Some(dir.path().join("lanes"));

        let ctx = crate::app::tests::headless();
        let changes = workspace::git_status(&proj_dir).unwrap();
        let (changed, changed_dirs) = crate::app::ws::changed_paths(&proj_dir, &changes);
        app.ws.project = Some(pid);
        app.ws.dir = Some(proj_dir.clone());
        app.ws.changes.loaded = true;
        app.ws.changes.at = Some(Instant::now());
        app.ws.changes.changes = Some(std::rc::Rc::new(changes));
        app.ws.changes.changed = changed;
        app.ws.changes.changed_dirs = changed_dirs;
        app.ws.changes.rx.spawn(&ctx, || Some(Vec::new()));

        app.attach_lane_worktree(sid, "lane").unwrap();
        assert!(!app.ws.changes.loaded);
        assert!(app.ws.changes.at.is_none());
        assert!(app.ws.changes.changes.is_none());
        assert!(app.ws.changes.changed.is_empty());
        assert!(app.ws.changes.changed_dirs.is_empty());
        assert!(!app.ws.changes.rx.is_busy());

        // Agora popula mudanças do worktree e valida que `clear_lane_session` também limpa tudo.
        let wt_dir = app.store.session(sid).unwrap().cwd.clone().unwrap();
        std::fs::write(wt_dir.join("src/a.rs"), "pub fn a() { let _ = 2; }\n").unwrap();
        let wt_changes = workspace::git_status(&wt_dir).unwrap();
        let (wt_changed, wt_dirs) = crate::app::ws::changed_paths(&wt_dir, &wt_changes);
        app.ws.dir = Some(wt_dir.clone());
        app.ws.changes.loaded = true;
        app.ws.changes.at = Some(Instant::now());
        app.ws.changes.changes = Some(std::rc::Rc::new(wt_changes));
        app.ws.changes.changed = wt_changed;
        app.ws.changes.changed_dirs = wt_dirs;

        app.clear_lane_session(sid);
        assert!(!app.ws.changes.loaded);
        assert!(app.ws.changes.at.is_none());
        assert!(app.ws.changes.changes.is_none());
        assert!(app.ws.changes.changed.is_empty());
        assert!(app.ws.changes.changed_dirs.is_empty());
        assert!(!app.ws.changes.rx.is_busy());
    }

    #[test]
    fn discard_lane_detaches_session_when_project_repo_is_missing() {
        let dir = crate::util::TestDir::new("discard-stale-lane");
        let git = |cwd: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(cwd)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "git {args:?}"
            );
        };
        let proj_dir = dir.path().join("proj");
        let other_dir = dir.path().join("other");
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        git(&proj_dir, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Pessoa"),
            ("user.email", "pessoa@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&proj_dir, &["config", k, v]);
        }
        std::fs::write(proj_dir.join("a.txt"), "seed\n").unwrap();
        git(&proj_dir, &["add", "-A"]);
        git(&proj_dir, &["commit", "-q", "-m", "seed"]);

        let mut st = Store::default();
        let pid = st.add_project("App", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
        let sid = st.add_session(pid);
        st.selected_session = Some(sid);
        let mut app = App::new(st, None, None);
        app.lanes.root = Some(dir.path().join("lanes"));
        app.attach_lane_worktree(sid, "stale").unwrap();
        let lane_cwd = app.store.session(sid).unwrap().cwd.clone().unwrap();
        // D5: active background subagent in lane blocks integrate/discard until stopped.
        let local_key = format!("__local_{sid}");
        let active_sub = crate::slim::SubagentInfo {
            id: "sub-lane-1".into(),
            role: "Worker".into(),
            prompt_summary: String::new(),
            mode: slim_core::OperatingMode::Auto,
            status: crate::slim::SubagentStatus::Running,
            activity: "editing".into(),
            steps: Vec::new(),
            live_text: String::new(),
            thinking: false,
            live_thinking: String::new(),
            result: None,
            error: None,
            elapsed_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            uncached_input_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            provider: None,
            model: None,
            model_tier: Default::default(),
            worktree_path: None,
            turns_used: 0,
            max_turns: 10,
            total_steps: 0,
            update_seq: 1,
            tool_call_id: None,
            pending_steers: 0,
            queued_messages: 0,
        };
        crate::slim::demo_live_subagents(&lane_cwd, &local_key, vec![active_sub]);
        let proj = app.store.project(pid).unwrap().clone();
        app.discard_lane(sid, &proj);
        assert!(
            app.store.session(sid).unwrap().work.is_some(),
            "discard_lane must refuse while a background subagent is active in the lane"
        );
        crate::slim::demo_live_subagents(&lane_cwd, &local_key, Vec::new());

        // Simula pasta do projeto trocada para um diretório sem repositório git.
        app.store.project_mut(pid).unwrap().path = other_dir.clone();
        app.lanes.discard_confirm = Some(sid);
        let proj = app.store.project(pid).unwrap().clone();
        app.discard_lane(sid, &proj);

        let s = app.store.session(sid).unwrap();
        assert!(
            s.work.is_none(),
            "s.work não pode ficar preso quando repo_root falha"
        );
        assert!(s.cwd.is_none(), "s.cwd não pode ficar preso");
        assert!(app.lanes.discard_confirm.is_none());
        assert_eq!(app.active_workspace_dir(&proj), other_dir);
    }

    #[test]
    fn prop_r1_z4_1_auto_lane_and_swarm_coordinator_isolation() {
        // 1. Propriedade pura em sessões com lane ativa: nunca viram coordenador de swarm.
        crate::prop_harness::check(
            "prop_r1_z4_1_lane_guard",
            64,
            |r| {
                let kind = if r.bool() {
                    Workspace::Copy
                } else {
                    Workspace::Clone
                };
                let branch = format!("slim/{}", r.ident(10));
                let task = r.utf8_str(10);
                let composer = r.ascii_str(14);
                let had_messages = r.bool();
                (kind, branch, task, composer, had_messages)
            },
            |_| Vec::new(),
            |(kind, branch, task, composer, had_messages)| {
                let mut st = Store::default();
                let pid = st.add_project(
                    "p",
                    PathBuf::from("/tmp/proj"),
                    AgentKind::Mock,
                    Autonomy::Edit,
                );
                let sid = st.add_session(pid);
                st.selected_session = Some(sid);
                {
                    let s = st.session_mut(sid).unwrap();
                    s.cwd = Some(PathBuf::from("/tmp/lanes/s-1"));
                    s.work = Some(Work {
                        kind: *kind,
                        root: PathBuf::from("/tmp/lanes/s-1"),
                        cwd: PathBuf::from("/tmp/lanes/s-1"),
                        branch: branch.clone(),
                        base: "deadbeef".into(),
                        landed: String::new(),
                    });
                    if *had_messages {
                        s.messages.push(Msg::User {
                            text: "anterior".into(),
                            at_ms: 1,
                            model: String::new(),
                        });
                    }
                }
                let mut app = App::new(st, None, None);
                if app.swarm_offer(Some(sid)) != Some(false) {
                    return Err("swarm_offer allowed isolated lane session".into());
                }
                let cmd = if task.trim().is_empty() {
                    "/swarm audite".to_string()
                } else {
                    format!("/swarm {task}")
                };
                if app.swarm_on_send(sid, &cmd).is_some() {
                    return Err("swarm_on_send accepted isolated lane session".into());
                }
                let s = app.store.session(sid).unwrap();
                if s.swarm.is_some()
                    || s.work.is_none()
                    || !matches!(s.messages.last(), Some(Msg::Status { is_error: true, .. }))
                {
                    return Err("lane session state corrupted after blocked swarm_on_send".into());
                }
                app.composer = composer.clone();
                app.toggle_swarm(Some(sid), pid);
                if app.store.session(sid).unwrap().swarm.is_some() {
                    return Err("toggle_swarm turned lane session into coordinator".into());
                }
                if app.store.selected_session.is_some() || app.draft_project != Some(pid) {
                    return Err("toggle_swarm did not switch to new draft session".into());
                }
                if !app.composer.starts_with("/swarm") {
                    return Err(format!(
                        "toggle_swarm lost /swarm prefix: {:?}",
                        app.composer
                    ));
                }
                Ok(())
            },
        );

        // 2. Propriedade em repositório git: comandos `/swarm` nunca criam auto-lane, enquanto
        // mensagens normais (e quase-comandos como `/swarmy`) isolam quando `dirty || other_busy`.
        let seed = crate::util::SeedGitRepo::new("seed-r1-z4-1", &[("a.txt", "seed\n")]);
        let seq = std::cell::Cell::new(0usize);
        crate::prop_harness::check_no_shrink(
            "prop_r1_z4_1_auto_lane",
            8,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                let (dirty, other_busy) = if idx < 4 {
                    ((idx & 1) != 0, (idx & 2) != 0)
                } else {
                    (r.bool(), r.bool())
                };
                let lead = *r.pick(&["", "  ", "\t", " \n"]);
                let sep = *r.pick(&[" ", "  ", "\n", "\r\n", "\t"]);
                let empty_task = r.bool();
                let task = if empty_task {
                    String::new()
                } else {
                    let t = r.utf8_str(8);
                    if t.trim().is_empty() {
                        "audite α".into()
                    } else {
                        t
                    }
                };
                let normal_prompt = *r.pick(&[
                    "oi tudo bem",
                    "/swarmy nao e swarm",
                    "use /swarm depois",
                    "corrija o bug 🔧",
                ]);
                (
                    dirty,
                    other_busy,
                    lead,
                    sep,
                    empty_task,
                    task,
                    normal_prompt.to_string(),
                )
            },
            |(dirty, other_busy, lead, sep, empty_task, task, normal_prompt)| {
                let dir = crate::util::TestDir::new("prop-r1-z4-1");
                let proj = dir.path().join("proj");
                let lanes_root = dir.path().join("lanes");
                seed.clone_to(&proj);
                if *dirty {
                    std::fs::write(proj.join("a.txt"), "dirty\n").unwrap();
                }

                let mut st = Store::default();
                st.settings.auto_lanes = true;
                let pid = st.add_project("App", proj.clone(), AgentKind::Mock, Autonomy::Edit);
                let s_other = st.add_session(pid);
                let s_swarm = st.add_session(pid);
                let s_norm = st.add_session(pid);
                let mut app = App::new(st, None, None);
                app.lanes.root = Some(lanes_root.clone());
                app.swarm.root = dir.path().join("swarms");

                if *other_busy {
                    let (h, _tx) = crate::slim::scripted_run();
                    app.runs.insert(s_other, h);
                }

                let swarm_cmd = if *empty_task {
                    format!("{lead}/swarm{sep}")
                } else {
                    format!("{lead}/swarm{sep}{task}")
                };
                app.send(s_swarm, swarm_cmd.clone());
                {
                    let sess = app.store.session(s_swarm).unwrap();
                    if sess.work.is_some() || sess.cwd.is_some() {
                        app.drop_runs(s_swarm);
                        app.drop_runs(s_other);
                        return Err(format!("auto-lane leaked worktree for {swarm_cmd:?}"));
                    }
                    if *empty_task {
                        if sess.swarm.is_some() {
                            app.drop_runs(s_swarm);
                            app.drop_runs(s_other);
                            return Err("empty /swarm unexpectedly attached swarm".into());
                        }
                    } else if sess.swarm.is_none() || app.run_cwd(sess) != Some(proj.clone()) {
                        app.drop_runs(s_swarm);
                        app.drop_runs(s_other);
                        return Err("non-empty /swarm failed to attach coordinator in proj".into());
                    }
                }
                if lanes_root.exists() && std::fs::read_dir(&lanes_root).unwrap().next().is_some() {
                    app.drop_runs(s_swarm);
                    app.drop_runs(s_other);
                    return Err("lanes_root not empty after /swarm command".into());
                }
                app.drop_runs(s_swarm);

                app.send(s_norm, normal_prompt.clone());
                let should_isolate = *dirty || *other_busy;
                let work_root = {
                    let sess = app.store.session(s_norm).unwrap();
                    if sess.swarm.is_some() {
                        app.drop_runs(s_norm);
                        app.drop_runs(s_other);
                        return Err(format!("normal prompt {normal_prompt:?} triggered swarm"));
                    }
                    if should_isolate {
                        let Some(w) = sess.work.as_ref() else {
                            app.drop_runs(s_norm);
                            app.drop_runs(s_other);
                            return Err("normal prompt missed auto-lane when dirty/busy".into());
                        };
                        if sess.cwd.as_ref() != Some(&w.cwd) || !w.root.exists() {
                            app.drop_runs(s_norm);
                            app.drop_runs(s_other);
                            return Err("auto-lane cwd/root mismatch".into());
                        }
                        Some(w.root.clone())
                    } else {
                        if sess.work.is_some() {
                            app.drop_runs(s_norm);
                            app.drop_runs(s_other);
                            return Err("clean idle repo unexpectedly created auto-lane".into());
                        }
                        None
                    }
                };
                app.drop_runs(s_norm);
                app.drop_runs(s_other);
                if let Some(root) = work_root {
                    app.cleanup_session_lane(s_norm);
                    if root.exists() {
                        return Err("cleanup_session_lane left worktree on disk".into());
                    }
                }
                Ok(())
            },
        );
    }

    #[test]
    fn prop_r5_z4_1_integrate_and_discard_lane_clear_agent_state() {
        let git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {:?}", out);
        };

        let seed = crate::util::SeedGitRepo::new("seed-r5-z4-1", &[("seed.txt", "seed\n")]);
        let seq = std::cell::Cell::new(0usize);
        crate::prop_harness::check_no_shrink(
            "prop_r5_z4_1_lane_clear",
            8,
            |r| {
                let idx = seq.get();
                seq.set(idx + 1);
                let (integrate, commit_before, has_recover) = if idx < 8 {
                    ((idx & 1) != 0, (idx & 2) != 0, (idx & 4) != 0)
                } else {
                    (r.bool(), r.bool(), r.bool())
                };
                let slug = r.ident(10);
                let agent_sess_id = format!("sess-{}", r.ident(12));
                let stored_kind = if r.bool() {
                    AgentKind::Slim
                } else {
                    AgentKind::Mock
                };
                let rel_file = r.rel_path(2);
                let follow_up = r.utf8_str(10);
                let follow_up = if follow_up.trim().is_empty() {
                    "follow-up".into()
                } else {
                    follow_up
                };
                (
                    integrate,
                    slug,
                    agent_sess_id,
                    stored_kind,
                    has_recover,
                    commit_before,
                    rel_file,
                    follow_up,
                )
            },
            |(
                integrate,
                slug,
                agent_sess_id,
                stored_kind,
                has_recover,
                commit_before,
                rel_file,
                follow_up,
            )| {
                let dir = crate::util::TestDir::new("prop-r5-z4-1");
                let proj_dir = dir.path().join("proj");
                seed.clone_to(&proj_dir);

                let mut st = Store::default();
                let pid = st.add_project("App", proj_dir.clone(), AgentKind::Slim, Autonomy::Edit);
                let sid = st.add_session(pid);
                let mut app = App::new(st, None, None);
                app.lanes.root = Some(dir.path().join("lanes"));
                app.accounts.connected
                    [crate::accounts::index(slim_tui::api::LoginProvider::OpenAiCodex)] = true;
                app.accounts.active = Some(slim_tui::api::LoginProvider::OpenAiCodex);
                app.accounts.offline = false;

                app.attach_lane_worktree(sid, slug)
                    .map_err(|e| format!("attach_lane_worktree: {e}"))?;
                {
                    let s = app.store.session_mut(sid).unwrap();
                    s.agent_session = Some(agent_sess_id.clone());
                    s.agent_session_kind = Some(*stored_kind);
                }
                if *has_recover {
                    app.recover.insert(
                        sid,
                        Recover {
                            kind: crate::slim::Recovery::Repair,
                            resend: Some("retry".into()),
                            confirm: false,
                            rx: bg::BgSlot::default(),
                        },
                    );
                }

                let w_cwd = app.store.session(sid).unwrap().cwd.clone().unwrap();
                let target_file = w_cwd.join(rel_file);
                if let Some(parent) = target_file.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::write(&target_file, format!("change in {slug}\n")).unwrap();
                if *commit_before {
                    git(&w_cwd, &["add", "-A"]);
                    git(&w_cwd, &["commit", "-q", "-m", "lane work"]);
                }

                let proj = app.store.project(pid).unwrap().clone();
                if *integrate {
                    app.integrate_lane(sid, &proj);
                } else {
                    app.discard_lane(sid, &proj);
                }

                let s = app.store.session(sid).unwrap();
                if s.work.is_some()
                    || s.cwd.is_some()
                    || s.agent_session.is_some()
                    || s.agent_session_kind.is_some()
                    || app.slim_session(sid).is_some()
                    || app.recover.contains_key(&sid)
                {
                    return Err(format!(
                        "lane state not fully cleared (integrate={integrate}): work={:?} cwd={:?} agent_session={:?} kind={:?} recover={}",
                        s.work.is_some(),
                        s.cwd,
                        s.agent_session,
                        s.agent_session_kind,
                        app.recover.contains_key(&sid)
                    ));
                }
                let pre = app
                    .prewarm_request(sid)
                    .ok_or_else(|| "prewarm_request returned None".to_string())?;
                if pre.cwd != proj.path || pre.resume.is_some() {
                    return Err(format!(
                        "prewarm_request stale: cwd={:?} resume={:?}",
                        pre.cwd, pre.resume
                    ));
                }
                let req = app
                    .run_request(sid, follow_up.clone())
                    .ok_or_else(|| "run_request returned None".to_string())?;
                if req.cwd != proj.path || req.resume.is_some() {
                    return Err(format!(
                        "run_request stale: cwd={:?} resume={:?}",
                        req.cwd, req.resume
                    ));
                }
                Ok(())
            },
        );
    }
}
