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
