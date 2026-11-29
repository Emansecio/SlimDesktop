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

impl App {
    /// Pasta raiz onde ficam os worktrees das sessões isoladas fora de swarm.
    pub(super) fn lanes_root(&self) -> PathBuf {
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
    fn attach_lane_worktree(&mut self, sid: u64, slug_hint: &str) -> Result<String, String> {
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
        if !self.store.settings.auto_lanes {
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
            self.ws.changes.changes.as_ref().is_some_and(|c| !c.is_empty())
        } else {
            workspace::git_status(&proj_path).is_some_and(|c| !c.is_empty())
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
            && s.work.is_some()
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
        let needs_refresh = match self.lanes.forecasts.get(&sid) {
            None => true,
            Some(e) => e.stamp != stamp || e.at.elapsed() >= FORECAST_TTL,
        };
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
            let tx = self.lanes.ch.sender();
            let proj_path = proj.path.clone();
            let w_bg = w.clone();
            if let Err(err) = std::thread::Builder::new()
                .name("lane-forecast".into())
                .spawn(move || {
                    let res = worktree::forecast_merge(&proj_path, &w_bg);
                    let _ = tx.send((sid, stamp, seq, res));
                    crate::agent::wake();
                })
            {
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
        let mut do_integrate = false;
        let mut do_discard_ask = false;
        let mut do_discard_confirm = false;
        let mut do_discard_cancel = false;

        // O que a previsão diz, em uma frase: (texto, cor, dica com a lista inteira).
        let (status, tone, tip): (String, Color32, Option<String>) = match &state {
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
                (
                    format!(
                        "Conflito em {}{extra}",
                        files
                            .iter()
                            .take(2)
                            .map(String::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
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
        };
        let can_integrate = !busy
            && !matches!(
                state,
                ForecastState::Ready(
                    MergeForecast::NothingToLand
                        | MergeForecast::Conflict { .. }
                        | MergeForecast::Busy(_)
                )
            );

        // Uma linha só: o branch e o que a previsão diz à esquerda (cortado se faltar largura), as
        // ações à direita. Confirmando o descarte, "Integrar" dá lugar a "Confirmar" e "Cancelar".
        egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(theme::RADIUS_S))
            .inner_margin(Margin { left: 8, right: 4, top: 4, bottom: 4 })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT_SM), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                    if confirm {
                        if Btn::new("Cancelar", Kind::Quiet).small().show(ui, &p).clicked() {
                            do_discard_cancel = true;
                        }
                        let ok = ui.add_enabled_ui(!busy, |ui| Btn::new("Confirmar descarte", Kind::Danger).small().show(ui, &p)).inner;
                        if ok.on_hover_text("Remove o worktree isolado e volta para a pasta principal do projeto.").clicked() {
                            do_discard_confirm = true;
                        }
                    } else {
                        let disc = ui.add_enabled_ui(!busy, |ui| Btn::new("Descartar", Kind::Secondary).small().show(ui, &p)).inner;
                        if disc.on_hover_text(if busy { "Aguarde o agente terminar antes de descartar." } else { "Descartar esta sessão isolada (pede confirmação)." }).clicked() {
                            do_discard_ask = true;
                        }
                        let integrate_tip = if busy {
                            "Aguarde o agente terminar antes de integrar."
                        } else if matches!(state, ForecastState::Ready(MergeForecast::Conflict { .. })) {
                            "Resolva os conflitos antes de integrar ao checkout principal."
                        } else if matches!(state, ForecastState::Ready(MergeForecast::NothingToLand)) {
                            "Ainda não há alterações nesta sessão isolada."
                        } else {
                            "Faz snapshot, integra ao checkout principal e remove o worktree."
                        };
                        let integrate = ui.add_enabled_ui(can_integrate, |ui| Btn::new("Integrar", Kind::Primary).small().show(ui, &p)).inner;
                        if integrate.on_hover_text(integrate_tip).clicked() {
                            do_integrate = true;
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                        ui.label(RichText::new(format!("⎇ {}", elide_chars(short_branch(&w.branch), 28))).font(FontId::monospace(theme::MONO_SMALL)).color(p.ink));
                        if matches!(state, ForecastState::Loading) {
                            spinner_inline(ui, &p);
                        }
                        let said = ui.add(egui::Label::new(RichText::new(status).size(theme::FS_CAPTION).color(tone)).truncate());
                        if let Some(tip) = tip {
                            said.on_hover_text(tip);
                        }
                    });
                });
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

    fn close_lane_engine(&self, sid: u64, cwd: &Path) {
        if let Some(id) = self
            .store
            .session(sid)
            .and_then(|s| s.agent_session.as_deref())
        {
            crate::slim::close_engine(cwd, id);
        }
    }

    fn integrate_lane(&mut self, sid: u64, proj: &Project) {
        let Some(mut w) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_none())
            .and_then(|s| s.work.clone())
        else {
            return;
        };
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
            self.toast_with("Não há alterações para integrar.", ToastIcon::Info, None);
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
        let root = self.lanes_root();
        let remove_err = worktree::remove_under(&proj.path, &root, &w).err();
        if let Some(s) = self.store.session_mut(sid) {
            s.work = None;
            s.cwd = None;
        }
        self.clear_lane_forecast(sid);
        self.reset_ws_for_lane_switch(sid);
        self.mark_dirty();
        match remove_err {
            None => self.toast_with(
                format!("Alterações integradas ao projeto ({head})."),
                ToastIcon::Ok,
                None,
            ),
            Some(e) => self.toast_with(
                format!("Integrado ({head}), mas não removi a pasta temporária: {e}"),
                ToastIcon::Info,
                None,
            ),
        }
    }

    fn discard_lane(&mut self, sid: u64, proj: &Project) {
        let Some(w) = self
            .store
            .session(sid)
            .filter(|s| s.swarm.is_none())
            .and_then(|s| s.work.clone())
        else {
            self.lanes.discard_confirm = None;
            return;
        };
        self.lanes.discard_confirm = None;
        self.close_lane_engine(sid, &w.cwd);
        let root = self.lanes_root();
        if let Err(e) = worktree::remove_under(&proj.path, &root, &w) {
            self.toast_error(format!("Não consegui remover o worktree: {e}"));
            return;
        }
        if let Some(s) = self.store.session_mut(sid) {
            s.work = None;
            s.cwd = None;
        }
        self.clear_lane_forecast(sid);
        self.reset_ws_for_lane_switch(sid);
        self.mark_dirty();
        self.toast_with(
            "Sessão isolada descartada; voltando à pasta do projeto.",
            ToastIcon::Ok,
            None,
        );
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
}
