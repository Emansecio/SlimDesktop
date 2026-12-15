//! Aba "MCP" das Configurações: lista servidores MCP globais e do projeto, permite ativar,
//! desativar, adicionar, remover e confiar no projeto — sincronizando em tempo real com alterações
//! feitas no `slim.toml` (pelo próprio agente ou por `/mcp`) e com o estado ao vivo dos motores.

use super::*;
use slim_cli::mcp_desktop::{
    McpConfigEntry, McpConfigSnapshot, McpScope, mcp_add_server, mcp_ensure_global_server,
    mcp_remove_server, mcp_set_enabled, mcp_set_project_trust, mcp_snapshot,
};
use slim_tui::api::{McpServerView, McpStatusView, UiCommand};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, TryRecvError};
use std::time::SystemTime;

pub(crate) const CHROME_DEVTOOLS_MCP_NAME: &str = "chrome-devtools";
/// Descrição concisa (< 200 chars) exibida no bloco de consciência MCP do agente em todo turno
/// (Auto/Edit/Full e Code Mode) e indexada pela busca BM25 de ferramentas.
pub(crate) const CHROME_DEVTOOLS_MCP_DESCRIPTION: &str = "Chrome DevTools browser automation and debugging: navigate pages, click/fill forms, screenshots and DOM snapshots, inspect console, network, CSS, performance traces, and Lighthouse audits.";

/// Escolhe o comando do Chrome DevTools MCP: usa o binário local `chrome-devtools-mcp` se
/// instalado no `PATH` (inicia em ~0,5 s), ou cai para `npx -y chrome-devtools-mcp@latest`.
pub(crate) fn chrome_devtools_command() -> (String, Vec<String>) {
    if crate::agent::in_path("chrome-devtools-mcp") {
        ("chrome-devtools-mcp".into(), Vec::new())
    } else {
        (
            "npx".into(),
            vec!["-y".into(), "chrome-devtools-mcp@latest".into()],
        )
    }
}

/// Garante o servidor MCP global `chrome-devtools` uma única vez no `slim.toml` global.
/// Se a pessoa já configurou, desativou ou remover depois, respeita a escolha dela.
/// Devolve `true` quando o estado das preferências mudou e deve ser salvo.
pub(crate) fn ensure_chrome_devtools_mcp_global(settings: &mut crate::store::Settings) -> bool {
    if settings.chrome_devtools_mcp_bootstrapped {
        return false;
    }
    let (cmd, args) = chrome_devtools_command();
    if mcp_ensure_global_server(
        CHROME_DEVTOOLS_MCP_NAME,
        cmd,
        args,
        Some(CHROME_DEVTOOLS_MCP_DESCRIPTION.into()),
    )
    .is_ok()
    {
        settings.chrome_devtools_mcp_bootstrapped = true;
        return true;
    }
    false
}

const POLL_EVERY: Duration = Duration::from_millis(350);
const PULSE_FOR: f32 = 1.6;

type FileStamp = [Option<(u64, SystemTime)>; 3];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiskChange {
    None,
    Global,
    LocalOnly,
}

fn classify_stamp_change(prev: &FileStamp, next: &FileStamp) -> DiskChange {
    if prev[0] != next[0] {
        DiskChange::Global
    } else if prev[1..] != next[1..] {
        DiskChange::LocalOnly
    } else {
        DiskChange::None
    }
}

fn stat_of(path: Option<&Path>) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path?).ok()?;
    Some((m.len(), m.modified().ok()?))
}

fn current_stamp(snap: &McpConfigSnapshot, workspace: Option<&Path>) -> FileStamp {
    current_stamp_paths(snap.trust_path.as_deref(), workspace)
}

fn current_stamp_paths(trust: Option<&Path>, workspace: Option<&Path>) -> FileStamp {
    let global = slim_cli::global_config_path();
    let project = workspace.map(slim_cli::project_config_path);
    [
        stat_of(global.as_deref()),
        stat_of(project.as_deref()),
        stat_of(trust),
    ]
}

struct McpPollResult {
    poll_gen: u64,
    ws: Option<PathBuf>,
    rev: u64,
    detect_diff: bool,
    snapshot: Option<(McpConfigSnapshot, FileStamp, DiskChange)>,
    live_update: Option<(HashMap<String, McpServerView>, bool)>,
}

struct McpActionOutcome {
    ws: Option<PathBuf>,
    target_ws: Option<PathBuf>,
    trust_changed: Option<PathBuf>,
    pulse_name: Option<String>,
    toast: Option<String>,
    error: Option<String>,
    clear_add_form: bool,
    add_error: Option<String>,
    snapshot: Option<(McpConfigSnapshot, FileStamp, u64)>,
}

#[derive(Default)]
pub(super) struct McpUiState {
    /// Projeto selecionado para inspecionar servidores MCP (`None` = segue o projeto ativo ou só globais).
    project_id: Option<u64>,
    /// Se a pessoa escolheu explicitamente ver apenas servidores globais.
    global_only: bool,
    snapshot: McpConfigSnapshot,
    snapshot_ws: Option<PathBuf>,
    loaded: bool,
    stamp: FileStamp,
    last_poll: Option<Instant>,
    live_rev: u64,
    /// Cache de status ao vivo por servidor, atualizado só quando `live_rev` ou projeto muda.
    live_views: HashMap<String, McpServerView>,
    live_views_rev: u64,
    live_views_ws: Option<PathBuf>,
    engine_alive: bool,
    /// Worker em background para sondagem de disco (`stat`/`mcp_snapshot`) sem travar a UI.
    poll_rx: Option<mpsc::Receiver<McpPollResult>>,
    poll_inflight: bool,
    poll_gen: u64,
    poll_ws: Option<PathBuf>,
    /// Worker em background para gravações em `slim.toml` / `TrustStore` sem travar a UI.
    action_rx: Option<mpsc::Receiver<McpActionOutcome>>,
    action_inflight: bool,
    /// Servidores recém-criados ou atualizados (pulso suave em tempo real).
    pulses: HashMap<String, Instant>,
    /// Formulário inline "+ Adicionar servidor".
    add_open: bool,
    add_name: String,
    /// `0` = Comando (stdio), `1` = URL (HTTP).
    add_kind: usize,
    add_target: String,
    add_global: bool,
    add_error: Option<String>,
    /// Confirmação em 2 passos para remover um servidor.
    ask_remove: Option<(String, McpScope, Instant)>,
    /// Erro recente de alguma ação (ex.: falha ao gravar `slim.toml`).
    action_error: Option<String>,
}

fn fetch_live_views(ws: Option<&Path>) -> (HashMap<String, McpServerView>, bool) {
    let views = ws
        .map(|w| {
            crate::slim::live_mcp_servers(w)
                .into_iter()
                .map(|v| (v.name.clone(), v))
                .collect()
        })
        .unwrap_or_default();
    let alive = ws.is_some_and(crate::slim::has_live_engine);
    (views, alive)
}

impl McpUiState {
    /// Reseta a seleção automática de projeto quando o diálogo de Configurações abre.
    pub(super) fn on_open(&mut self, active_pid: Option<u64>) {
        if !self.global_only {
            self.project_id = active_pid;
        }
        self.last_poll = None;
        self.action_error = None;
    }

    fn apply_loaded_snapshot(
        &mut self,
        workspace: Option<&Path>,
        next: McpConfigSnapshot,
        stamp: FileStamp,
        rev: u64,
        detect_diff: bool,
    ) {
        if detect_diff && self.loaded && self.snapshot_ws.as_deref() == workspace {
            let prev: HashMap<(&str, McpScope), (bool, &str, bool)> = self
                .snapshot
                .entries
                .iter()
                .map(|e| {
                    (
                        (e.name.as_str(), e.scope),
                        (e.enabled, e.target.as_str(), e.untrusted),
                    )
                })
                .collect();
            let now = Instant::now();
            for e in &next.entries {
                let key = (e.name.as_str(), e.scope);
                let cur = (e.enabled, e.target.as_str(), e.untrusted);
                if prev.get(&key) != Some(&cur) {
                    self.pulses.insert(e.name.clone(), now);
                }
            }
        }
        self.stamp = stamp;
        self.snapshot = next;
        self.snapshot_ws = workspace.map(Path::to_path_buf);
        self.loaded = true;
        self.last_poll = Some(Instant::now());
        self.live_rev = rev;
    }

    #[cfg(test)]
    fn reload(&mut self, workspace: Option<&Path>, detect_diff: bool) {
        let next = mcp_snapshot(workspace);
        let stamp = current_stamp(&next, workspace);
        let rev = crate::slim::live_mcp_revision();
        self.apply_loaded_snapshot(workspace, next, stamp, rev, detect_diff);
    }

    #[cfg(test)]
    fn reload_if_stamp_changed(&mut self, workspace: Option<&Path>) -> DiskChange {
        let stamp_now = current_stamp(&self.snapshot, workspace);
        let change = classify_stamp_change(&self.stamp, &stamp_now);
        if change == DiskChange::None {
            return DiskChange::None;
        }
        self.reload(workspace, true);
        change
    }

    /// Confere mudanças em disco de forma síncrona (usada em testes unitários).
    #[cfg(test)]
    fn sync_realtime(&mut self, workspace: Option<&Path>) -> DiskChange {
        let ws_changed = self.snapshot_ws.as_deref() != workspace;
        let rev_now = crate::slim::live_mcp_revision();
        if !self.loaded || ws_changed {
            self.reload(workspace, false);
            return DiskChange::None;
        }
        let mut disk_changed = DiskChange::None;
        if self.last_poll.is_none_or(|t| t.elapsed() >= POLL_EVERY) {
            self.last_poll = Some(Instant::now());
            disk_changed = self.reload_if_stamp_changed(workspace);
        }
        if rev_now != self.live_rev {
            self.live_rev = rev_now;
            let _ = self.reload_if_stamp_changed(workspace);
        }
        disk_changed
    }

    /// Drena resultados em background e dispara nova sondagem assíncrona quando necessário (`NMCP-B1`).
    fn sync_realtime_async(&mut self, ctx: &egui::Context, workspace: Option<&Path>) -> DiskChange {
        let mut disk_changed = DiskChange::None;
        if let Some(rx) = &self.poll_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.poll_inflight = false;
                    self.poll_rx = None;
                    self.poll_ws = None;
                    if res.poll_gen == self.poll_gen && res.ws.as_deref() == workspace {
                        self.last_poll = Some(Instant::now());
                        self.live_rev = res.rev;
                        if let Some((views, alive)) = res.live_update {
                            self.live_views = views;
                            self.engine_alive = alive;
                            self.live_views_rev = res.rev;
                            self.live_views_ws = res.ws.clone();
                        }
                        if let Some((snap, stamp, change)) = res.snapshot {
                            self.apply_loaded_snapshot(
                                workspace,
                                snap,
                                stamp,
                                res.rev,
                                res.detect_diff,
                            );
                            disk_changed = change;
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.poll_inflight = false;
                    self.poll_rx = None;
                    self.poll_ws = None;
                }
            }
        }

        let ws_changed = self.snapshot_ws.as_deref() != workspace;
        if self.poll_inflight && self.poll_ws.as_deref() != workspace {
            self.poll_inflight = false;
            self.poll_rx = None;
            self.poll_ws = None;
        }
        let rev_now = crate::slim::live_mcp_revision();
        let due_poll = self.last_poll.is_none_or(|t| t.elapsed() >= POLL_EVERY);
        let need_live =
            self.live_views_ws.as_deref() != workspace || rev_now != self.live_views_rev;
        let force_reload = !self.loaded || ws_changed;

        if !self.poll_inflight
            && (force_reload || due_poll || rev_now != self.live_rev || need_live)
        {
            self.poll_gen = self.poll_gen.wrapping_add(1);
            let poll_gen = self.poll_gen;
            let ws_buf = workspace.map(Path::to_path_buf);
            let prev_stamp = self.stamp;
            let prev_trust = self.snapshot.trust_path.clone();
            let detect_diff = !force_reload;
            let want_live = force_reload || need_live || due_poll;
            let (tx, rx) = mpsc::channel();
            self.poll_rx = Some(rx);
            self.poll_inflight = true;
            self.poll_ws = ws_buf.clone();
            self.last_poll = Some(Instant::now());
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let rev = crate::slim::live_mcp_revision();
                let stamp_now = current_stamp_paths(prev_trust.as_deref(), ws_buf.as_deref());
                let raw_change = classify_stamp_change(&prev_stamp, &stamp_now);
                let snapshot = if force_reload || raw_change != DiskChange::None {
                    let snap = mcp_snapshot(ws_buf.as_deref());
                    let next_stamp = current_stamp(&snap, ws_buf.as_deref());
                    let reported_change = if force_reload {
                        DiskChange::None
                    } else {
                        raw_change
                    };
                    Some((snap, next_stamp, reported_change))
                } else {
                    None
                };
                let live_update = want_live.then(|| fetch_live_views(ws_buf.as_deref()));
                let _ = tx.send(McpPollResult {
                    poll_gen,
                    ws: ws_buf,
                    rev,
                    detect_diff,
                    snapshot,
                    live_update,
                });
                ctx.request_repaint();
                crate::agent::wake();
            });
        }
        disk_changed
    }

    fn pulse_of(&self, name: &str) -> f32 {
        self.pulses.get(name).map_or(0.0, |t| {
            (1.0 - t.elapsed().as_secs_f32() / PULSE_FOR).clamp(0.0, 1.0)
        })
    }
}

/// Quebra uma linha de comando simples respeitando aspas simples e duplas (para o formulário stdio).
fn split_command_line(raw: &str) -> Result<(String, Vec<String>), String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            Some(_) => cur.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                in_word = true;
            }
            None if c.is_whitespace() => {
                if in_word {
                    parts.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            None => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return Err("Aspas abertas sem fechar no comando.".into());
    }
    if in_word {
        parts.push(cur);
    }
    let Some((cmd, args)) = parts.split_first() else {
        return Err("Informe o comando para iniciar o servidor (ex.: npx -y @modelcontextprotocol/server-github).".into());
    };
    Ok((cmd.clone(), args.to_vec()))
}

enum McpAct {
    Toggle(String, McpScope, bool),
    AskRemove(String, McpScope),
    Remove(String, McpScope),
    TrustProject(bool),
    LiveCmd(UiCommand),
    OpenConfig(PathBuf),
    SubmitAdd,
}

fn live_status_summary(
    entry: &McpConfigEntry,
    live: Option<&McpServerView>,
    p: &Palette,
) -> (bool, Color32, bool, String, Option<String>) {
    if let Some(err) = &entry.invalid {
        return (
            false,
            p.danger,
            false,
            "Configuração inválida".into(),
            Some(err.clone()),
        );
    }
    if !entry.enabled {
        return (false, p.text3, false, "Desativado".into(), None);
    }
    if entry.untrusted {
        return (
            false,
            p.warning,
            false,
            "Aguardando confiança no projeto".into(),
            None,
        );
    }
    let Some(v) = live else {
        return (
            true,
            p.success,
            false,
            "Ativo (conecta ao iniciar conversa)".into(),
            None,
        );
    };
    let extra_err = v
        .error
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.lines().next().unwrap_or(s).to_string());
    let tools_str = match v.tools {
        Some(1) => " · 1 ferramenta".to_string(),
        Some(n) => format!(" · {n} ferramentas"),
        None => String::new(),
    };
    match v.status {
        McpStatusView::Ready => (
            true,
            p.success,
            false,
            format!("Conectado{tools_str}"),
            None,
        ),
        McpStatusView::Connecting => (false, p.text2, true, "Conectando…".into(), None),
        McpStatusView::NeedsAuth => (
            false,
            p.warning,
            false,
            "Precisa entrar (OAuth)".into(),
            extra_err,
        ),
        McpStatusView::Untrusted => (
            false,
            p.warning,
            false,
            "Aguardando confiança no projeto".into(),
            None,
        ),
        McpStatusView::Failed => (
            false,
            p.danger,
            false,
            "Falhou ao conectar".into(),
            extra_err,
        ),
        McpStatusView::Disabled => (false, p.text3, false, "Desativado".into(), None),
        McpStatusView::Disconnected => (
            true,
            p.text3,
            false,
            format!("Pronto (sob demanda){tools_str}"),
            None,
        ),
    }
}

fn form_text_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    id_salt: &str,
    text: &mut String,
    hint: &str,
) {
    ui.horizontal(|ui| {
        providers::lbl_s(ui, label, p.text2);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let w = ui.available_width().clamp(160.0, 320.0);
            mcp_text_field(ui, p, Id::unique(id_salt), text, hint, w);
        });
    });
}

fn form_seg_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    id_salt: &str,
    labels: &[&str],
    selected: usize,
    width: f32,
) -> Option<usize> {
    let mut picked = None;
    ui.horizontal(|ui| {
        providers::lbl_s(ui, label, p.text2);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.allocate_ui(Vec2::new(width, 32.0), |ui| {
                picked = fit_segmented(
                    ui,
                    p,
                    Id::unique(id_salt),
                    labels,
                    selected,
                    0.0,
                    |_, _, _, _| {},
                );
            });
        });
    });
    picked
}

struct McpRowCx<'a> {
    p: &'a Palette,
    live_views: &'a HashMap<String, McpServerView>,
    mcp_ui: &'a McpUiState,
    engine_alive: bool,
    cfg_path: Option<&'a PathBuf>,
    acts: &'a mut Vec<McpAct>,
}

fn mcp_cmd_pick(ui: &mut Ui, p: &Palette, icon: (&str, Color32), title: &str, desc: &str) -> bool {
    pick_row(ui, p, Some(icon), title, desc, false).clicked()
}

fn draw_mcp_row(ui: &mut Ui, cx: &mut McpRowCx<'_>, entry: &McpConfigEntry) {
    let p = cx.p;
    let live = cx.live_views.get(&entry.name);
    let pulse = cx.mcp_ui.pulse_of(&entry.name);
    let (ok, color, busy, status_word, err_detail) = live_status_summary(entry, live, p);
    let needs_auth = live.is_some_and(|v| v.status == McpStatusView::NeedsAuth);
    let ask_left = cx
        .mcp_ui
        .ask_remove
        .as_ref()
        .filter(|(nm, sc, _)| nm == &entry.name && *sc == entry.scope)
        .and_then(|(_, _, t)| providers::CONFIRM_FOR.checked_sub(t.elapsed()));

    providers::pulse_row(ui, p, pulse, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(theme::ROW_H_DESC);
            let (tile, _) =
                ui.allocate_exact_size(Vec2::splat(providers::SETTINGS_TILE), Sense::hover());
            let icon_c = if entry.enabled && entry.invalid.is_none() {
                p.ink
            } else {
                p.text3
            };
            providers::settings_tile(ui, tile, p, pulse, |painter| {
                paint_icon(painter, tile.center(), "plug", 16.0, icon_c);
            });
            ui.add_space(theme::SPACE_XS);
            // Duas linhas em toda entrada: nome e etiquetas; estado e o comando (ou o
            // erro). A descrição e o erro inteiro ficam na dica.
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                let head = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                    ui.label(RichText::new(&entry.name).font(theme::medium(theme::FS_UI)));
                    providers::pill(ui, entry.transport, p.text2, 1.0);
                    if entry.exposure == "direct" {
                        providers::pill(ui, "direto", p.text3, 1.0);
                    }
                });
                if let Some(desc) = entry
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    head.response.on_hover_text(desc);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                    providers::status_mark(ui, ok, color, busy, p);
                    let word_c = if color == p.danger || color == p.warning {
                        color
                    } else {
                        p.text2
                    };
                    providers::lbl_s(ui, &status_word, word_c);
                    if let Some(err) = &err_detail {
                        let full = live
                            .and_then(|v| v.error.as_deref())
                            .map_or(err.as_str(), str::trim);
                        ui.add(
                            egui::Label::new(
                                RichText::new(err).size(theme::FS_CAPTION).color(p.danger),
                            )
                            .truncate(),
                        )
                        .on_hover_text(full);
                    } else if !entry.target.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&entry.target)
                                    .font(FontId::monospace(theme::MONO_SMALL))
                                    .color(p.text3),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&entry.target);
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if providers::confirm_or_menu(
                    ui,
                    p,
                    ask_left,
                    "Remove este servidor do slim.toml",
                    |ui| {
                        if cx.engine_alive
                            && entry.enabled
                            && !entry.untrusted
                            && entry.invalid.is_none()
                        {
                            if mcp_cmd_pick(
                                ui,
                                p,
                                ("↻", p.text2),
                                "Reconectar",
                                "Reinicia a conexão com o servidor",
                            ) {
                                cx.acts.push(McpAct::LiveCmd(UiCommand::McpReconnect {
                                    name: entry.name.clone(),
                                }));
                            }
                            if mcp_cmd_pick(
                                ui,
                                p,
                                ("✓", p.text2),
                                "Testar ferramentas",
                                "Confere se o servidor responde",
                            ) {
                                cx.acts.push(McpAct::LiveCmd(UiCommand::McpTest {
                                    name: entry.name.clone(),
                                }));
                            }
                            if needs_auth
                                && mcp_cmd_pick(
                                    ui,
                                    p,
                                    ("key", p.warning),
                                    "Entrar (OAuth)",
                                    "Abre a página de login no navegador",
                                )
                            {
                                cx.acts.push(McpAct::LiveCmd(UiCommand::McpLogin {
                                    name: entry.name.clone(),
                                    redirect_url: None,
                                }));
                            }
                            menu_rule(ui, p);
                        }
                        if let Some(path) = cx.cfg_path
                            && mcp_cmd_pick(
                                ui,
                                p,
                                ("📂", p.text2),
                                "Mostrar slim.toml no Finder",
                                "",
                            )
                        {
                            cx.acts.push(McpAct::OpenConfig(path.clone()));
                        }
                        if menu_danger(ui, p, "🗑", "Remover")
                            .on_hover_text("Pede confirmação antes de apagar do slim.toml")
                            .clicked()
                        {
                            cx.acts
                                .push(McpAct::AskRemove(entry.name.clone(), entry.scope));
                        }
                    },
                ) {
                    cx.acts
                        .push(McpAct::Remove(entry.name.clone(), entry.scope));
                }
                if entry.invalid.is_none() {
                    let tip = if entry.enabled {
                        "Desativar este servidor MCP"
                    } else {
                        "Ativar este servidor MCP"
                    };
                    if switch(ui, p, entry.enabled, tip).clicked() {
                        cx.acts.push(McpAct::Toggle(
                            entry.name.clone(),
                            entry.scope,
                            !entry.enabled,
                        ));
                    }
                }
                if needs_auth
                    && cx.engine_alive
                    && btn_sm(ui, "Entrar", Kind::Secondary, p).clicked()
                {
                    cx.acts.push(McpAct::LiveCmd(UiCommand::McpLogin {
                        name: entry.name.clone(),
                        redirect_url: None,
                    }));
                }
            });
        })
        .response
    });
}

fn draw_mcp_group(ui: &mut Ui, cx: &mut McpRowCx<'_>, title: &str, group: &[&McpConfigEntry]) {
    if group.is_empty() {
        return;
    }
    settings_group(ui, cx.p, title);
    option_group(ui, |ui| {
        for (n, entry) in group.iter().enumerate() {
            if n > 0 {
                providers::hairline(ui, cx.p);
            }
            draw_mcp_row(ui, cx, entry);
        }
    });
    ui.add_space(GROUP_GAP);
}

impl App {
    fn drain_mcp_action(&mut self, current_ws: Option<&Path>) {
        let Some(rx) = &self.mcp_ui.action_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(outcome) => {
                self.mcp_ui.action_inflight = false;
                self.mcp_ui.action_rx = None;
                self.mcp_ui.poll_gen = self.mcp_ui.poll_gen.wrapping_add(1);
                self.mcp_ui.poll_inflight = false;
                self.mcp_ui.poll_rx = None;
                self.mcp_ui.poll_ws = None;
                if outcome.ws.as_deref() == current_ws
                    && let Some((snap, stamp, rev)) = outcome.snapshot
                {
                    let detect = outcome.trust_changed.is_some();
                    self.mcp_ui
                        .apply_loaded_snapshot(current_ws, snap, stamp, rev, detect);
                } else {
                    self.mcp_ui.last_poll = None;
                }
                if let Some(name) = outcome.pulse_name {
                    self.mcp_ui.pulses.insert(name, Instant::now());
                }
                if outcome.clear_add_form {
                    self.mcp_ui.add_open = false;
                    self.mcp_ui.add_name.clear();
                    self.mcp_ui.add_target.clear();
                    self.mcp_ui.add_error = None;
                }
                if let Some(err) = outcome.add_error {
                    self.mcp_ui.add_error = Some(err);
                }
                if let Some(err) = outcome.error {
                    self.mcp_ui.action_error = Some(err);
                }
                if let Some(ws) = outcome.trust_changed {
                    crate::slim::notify_project_trust_changed_async(ws);
                } else if outcome.toast.is_some() {
                    crate::slim::reload_live_mcp_async(outcome.target_ws);
                }
                if let Some(msg) = outcome.toast {
                    self.toast(msg);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.mcp_ui.action_inflight = false;
                self.mcp_ui.action_rx = None;
            }
        }
    }

    fn spawn_mcp_action(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce() -> McpActionOutcome + Send + 'static,
    ) {
        if self.mcp_ui.action_inflight {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.mcp_ui.action_rx = Some(rx);
        self.mcp_ui.action_inflight = true;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = work();
            let _ = tx.send(outcome);
            ctx.request_repaint();
            crate::agent::wake();
        });
    }

    fn scope_workspace(workspace: Option<&Path>, scope: McpScope) -> Option<PathBuf> {
        (scope == McpScope::Project)
            .then_some(workspace)
            .flatten()
            .map(Path::to_path_buf)
    }

    pub(super) fn settings_mcp(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;

        // Resolve o projeto alvo sem clonar a lista inteira de projetos por frame (`NMCP-B5`).
        let selected_pid = self.selected_project_id();
        if !self.mcp_ui.global_only {
            let valid = self
                .mcp_ui
                .project_id
                .is_some_and(|id| self.store.projects.iter().any(|pr| pr.id == id));
            if !valid {
                self.mcp_ui.project_id =
                    selected_pid.or_else(|| self.store.projects.first().map(|pr| pr.id));
            }
        }
        let active_project: Option<(String, PathBuf)> = if self.mcp_ui.global_only {
            None
        } else {
            self.mcp_ui.project_id.and_then(|id| {
                self.store
                    .projects
                    .iter()
                    .find(|pr| pr.id == id)
                    .map(|pr| (pr.name.clone(), pr.path.clone()))
            })
        };
        let workspace: Option<PathBuf> = active_project.as_ref().map(|(_, path)| path.clone());

        self.drain_mcp_action(workspace.as_deref());

        // Atualização em tempo real em background; muda escopo global vs projeto conforme alteração.
        match self
            .mcp_ui
            .sync_realtime_async(ui.ctx(), workspace.as_deref())
        {
            DiskChange::Global => crate::slim::reload_live_mcp_async(None),
            DiskChange::LocalOnly => crate::slim::reload_live_mcp_async(workspace.clone()),
            DiskChange::None => {}
        }
        // Mantém a verificação em tempo real viva enquanto a aba MCP estiver aberta.
        if !self.mcp_ui.pulses.is_empty() {
            self.mcp_ui
                .pulses
                .retain(|_, t| t.elapsed().as_secs_f32() < PULSE_FOR);
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else {
            ui.ctx().request_repaint_after(POLL_EVERY);
        }

        let mut acts: Vec<McpAct> = Vec::new();
        let mut pick_proj: Option<Option<u64>> = None;

        page_header(
            ui,
            &p,
            "MCP",
            "Servidores externos de ferramentas usados pelo Slim. Atualiza em tempo real conforme você ou o agente configuram servidores.",
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if Btn::new(
                    if self.mcp_ui.add_open {
                        "Fechar"
                    } else {
                        "Adicionar"
                    },
                    Kind::Secondary,
                )
                .small()
                .icon(if self.mcp_ui.add_open { "✕" } else { "＋" }, p.ink)
                .show(ui, &p)
                .clicked()
                {
                    self.mcp_ui.add_open = !self.mcp_ui.add_open;
                    self.mcp_ui.add_error = None;
                    if self.mcp_ui.add_open {
                        self.mcp_ui.add_global = workspace.is_none();
                    }
                }
                if !self.store.projects.is_empty() {
                    let scope_label = match &active_project {
                        Some((name, _)) => elide_chars(name, 24),
                        None => "Somente globais".to_string(),
                    };
                    let resp = Btn::new(&scope_label, Kind::Ghost)
                        .small()
                        .icon("📁", p.text2)
                        .chevron()
                        .show(ui, &p)
                        .on_hover_text("Escolhe de qual projeto mostrar os servidores MCP locais junto dos globais");
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        for pr in &self.store.projects {
                            let on =
                                !self.mcp_ui.global_only && self.mcp_ui.project_id == Some(pr.id);
                            let desc = pr.path.display().to_string();
                            if pick_row(ui, &p, Some(("📁", p.text2)), &pr.name, &desc, on)
                                .clicked()
                            {
                                pick_proj = Some(Some(pr.id));
                            }
                        }
                        menu_rule(ui, &p);
                        if pick_row(
                            ui,
                            &p,
                            Some(("🌐", p.text2)),
                            "Somente globais",
                            "Mostra apenas servidores do slim.toml global",
                            self.mcp_ui.global_only,
                        )
                        .clicked()
                        {
                            pick_proj = Some(None);
                        }
                    });
                }
            },
        );
        if let Some(choice) = pick_proj {
            match choice {
                Some(pid) => {
                    self.mcp_ui.global_only = false;
                    self.mcp_ui.project_id = Some(pid);
                }
                None => {
                    self.mcp_ui.global_only = true;
                    self.mcp_ui.add_global = true;
                }
            }
        }

        let top_error = self
            .mcp_ui
            .action_error
            .clone()
            .or_else(|| self.mcp_ui.snapshot.error.clone());
        if let Some(err) = top_error {
            option_group(ui, |ui| {
                providers::error_line_with(ui, &p, &err, p.text2, false);
            });
            ui.add_space(theme::SPACE_M);
        }

        // Formulário inline "+ Adicionar servidor MCP".
        let add_open = self.mcp_ui.add_open;
        eased_collapse(ui, Id::unique("mcp-add-form"), add_open, |ui| {
            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(RichText::new("Novo servidor MCP").font(theme::medium(theme::FS_UI)));
                form_text_row(
                    ui,
                    &p,
                    "Nome",
                    "mcp-add-name",
                    &mut self.mcp_ui.add_name,
                    "ex.: github, postgres, docs",
                );
                if let Some(i) = form_seg_row(
                    ui,
                    &p,
                    "Transporte",
                    "mcp-add-kind",
                    &["Comando (stdio)", "URL (HTTP)"],
                    self.mcp_ui.add_kind,
                    260.0,
                ) {
                    self.mcp_ui.add_kind = i;
                    self.mcp_ui.add_error = None;
                }
                let (field_lbl, field_hint) = if self.mcp_ui.add_kind == 0 {
                    (
                        "Comando",
                        "npx -y @modelcontextprotocol/server-filesystem .",
                    )
                } else {
                    ("Endereço", "https://mcp.exemplo.com/mcp")
                };
                form_text_row(
                    ui,
                    &p,
                    field_lbl,
                    "mcp-add-target",
                    &mut self.mcp_ui.add_target,
                    field_hint,
                );
                if workspace.is_some()
                    && let Some(i) = form_seg_row(
                        ui,
                        &p,
                        "Onde salvar",
                        "mcp-add-scope",
                        &["Este projeto", "Global"],
                        usize::from(self.mcp_ui.add_global),
                        220.0,
                    )
                {
                    self.mcp_ui.add_global = i == 1;
                }
                if let Some(err) = &self.mcp_ui.add_error {
                    providers::error_line_with(ui, &p, err, p.danger, false);
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ready = !self.mcp_ui.add_name.trim().is_empty()
                            && !self.mcp_ui.add_target.trim().is_empty()
                            && !self.mcp_ui.action_inflight;
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                btn_sm(ui, "Salvar servidor", Kind::Primary, &p).clicked()
                            })
                            .inner
                        {
                            acts.push(McpAct::SubmitAdd);
                        }
                        if btn_sm(ui, "Cancelar", Kind::Ghost, &p).clicked() {
                            self.mcp_ui.add_open = false;
                            self.mcp_ui.add_error = None;
                        }
                    });
                });
            });
            ui.add_space(theme::SPACE_L);
        });

        let has_untrusted = self
            .mcp_ui
            .snapshot
            .entries
            .iter()
            .any(|e| e.untrusted && e.enabled);
        if has_untrusted && let Some((proj_name, _)) = &active_project {
            option_group(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), "alert", 15.0, p.warning);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(format!(
                                "Servidores locais de “{proj_name}” aguardam confiança"
                            ))
                            .font(theme::medium(theme::FS_SMALL)),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Por segurança, servidores definidos no slim.toml do projeto só iniciam após você confiar na pasta.",
                                )
                                .size(theme::FS_CAPTION)
                                .color(p.text3),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if btn_sm(ui, "Confiar neste projeto", Kind::Secondary, &p).clicked() {
                            acts.push(McpAct::TrustProject(true));
                        }
                    });
                });
            });
            ui.add_space(theme::SPACE_L);
        }

        let entries = &self.mcp_ui.snapshot.entries;
        if entries.is_empty() {
            option_group(ui, |ui| {
                ui.add_space(theme::SPACE_M);
                ui.vertical_centered(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), "plug", 22.0, p.text3);
                    ui.add_space(theme::SPACE_S);
                    ui.label(
                        RichText::new("Nenhum servidor MCP configurado")
                            .font(theme::medium(theme::FS_UI)),
                    );
                    ui.add_space(theme::SPACE_XS);
                    wrap_label(
                        ui,
                        "Adicione um servidor acima, use /mcp add no chat ou peça ao próprio agente para configurar um MCP — ele aparece aqui na hora.",
                        FontId::proportional(theme::FS_SMALL),
                        p.text3,
                        false,
                    );
                });
                ui.add_space(theme::SPACE_M);
            });
        } else {
            let proj_entries: Vec<&McpConfigEntry> = entries
                .iter()
                .filter(|e| e.scope == McpScope::Project)
                .collect();
            let global_entries: Vec<&McpConfigEntry> = entries
                .iter()
                .filter(|e| e.scope == McpScope::Global)
                .collect();
            let proj_title = match &active_project {
                Some((name, _)) => format!("Projeto · {name}"),
                None => "Projeto".to_string(),
            };
            let mut rcx = McpRowCx {
                p: &p,
                live_views: &self.mcp_ui.live_views,
                mcp_ui: &self.mcp_ui,
                engine_alive: self.mcp_ui.engine_alive,
                cfg_path: self.mcp_ui.snapshot.project_path.as_ref(),
                acts: &mut acts,
            };
            draw_mcp_group(ui, &mut rcx, &proj_title, &proj_entries);
            rcx.cfg_path = self.mcp_ui.snapshot.global_path.as_ref();
            draw_mcp_group(ui, &mut rcx, "Globais (todos os projetos)", &global_entries);
        }

        let mut shown_paths: HashSet<PathBuf> = HashSet::new();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 4.0);
            for (exists, path_opt, label) in [
                (
                    self.mcp_ui.stamp[1].is_some(),
                    self.mcp_ui.snapshot.project_path.as_ref(),
                    "Abrir slim.toml do projeto",
                ),
                (
                    self.mcp_ui.stamp[0].is_some(),
                    self.mcp_ui.snapshot.global_path.as_ref(),
                    "Abrir slim.toml global",
                ),
            ] {
                if exists
                    && let Some(path) = path_opt
                    && shown_paths.insert(path.clone())
                    && text_link(ui, label, theme::FS_CAPTION, &p).clicked()
                {
                    acts.push(McpAct::OpenConfig(path.clone()));
                }
            }
        });

        let ctx = ui.ctx().clone();
        for act in acts {
            self.mcp_ui.action_error = None;
            match act {
                McpAct::Toggle(name, scope, enabled) => {
                    self.mcp_ui.ask_remove = None;
                    let ws = workspace.clone();
                    let target_ws = Self::scope_workspace(workspace.as_deref(), scope);
                    self.spawn_mcp_action(&ctx, move || {
                        match mcp_set_enabled(ws.as_deref(), &name, scope, enabled) {
                            Ok(()) => {
                                let state = if enabled { "ativado" } else { "desativado" };
                                let snap = mcp_snapshot(ws.as_deref());
                                let stamp = current_stamp(&snap, ws.as_deref());
                                let rev = crate::slim::live_mcp_revision();
                                McpActionOutcome {
                                    ws,
                                    target_ws,
                                    trust_changed: None,
                                    pulse_name: Some(name.clone()),
                                    toast: Some(format!("MCP “{name}” {state}.")),
                                    error: None,
                                    clear_add_form: false,
                                    add_error: None,
                                    snapshot: Some((snap, stamp, rev)),
                                }
                            }
                            Err(err) => McpActionOutcome {
                                ws,
                                target_ws: None,
                                trust_changed: None,
                                pulse_name: None,
                                toast: None,
                                error: Some(format!("Não consegui atualizar “{name}”: {err}")),
                                clear_add_form: false,
                                add_error: None,
                                snapshot: None,
                            },
                        }
                    });
                }
                McpAct::AskRemove(name, scope) => {
                    self.mcp_ui.ask_remove = Some((name, scope, Instant::now()));
                }
                McpAct::Remove(name, scope) => {
                    self.mcp_ui.ask_remove = None;
                    let ws = workspace.clone();
                    let target_ws = Self::scope_workspace(workspace.as_deref(), scope);
                    self.spawn_mcp_action(&ctx, move || {
                        match mcp_remove_server(ws.as_deref(), &name, scope) {
                            Ok(_) => {
                                let snap = mcp_snapshot(ws.as_deref());
                                let stamp = current_stamp(&snap, ws.as_deref());
                                let rev = crate::slim::live_mcp_revision();
                                McpActionOutcome {
                                    ws,
                                    target_ws,
                                    trust_changed: None,
                                    pulse_name: None,
                                    toast: Some(format!("MCP “{name}” removido.")),
                                    error: None,
                                    clear_add_form: false,
                                    add_error: None,
                                    snapshot: Some((snap, stamp, rev)),
                                }
                            }
                            Err(err) => McpActionOutcome {
                                ws,
                                target_ws: None,
                                trust_changed: None,
                                pulse_name: None,
                                toast: None,
                                error: Some(format!("Não consegui remover “{name}”: {err}")),
                                clear_add_form: false,
                                add_error: None,
                                snapshot: None,
                            },
                        }
                    });
                }
                McpAct::TrustProject(trusted) => {
                    if let Some(ws) = workspace.clone() {
                        self.spawn_mcp_action(&ctx, move || {
                            match mcp_set_project_trust(&ws, trusted) {
                                Ok(()) => {
                                    let snap = mcp_snapshot(Some(&ws));
                                    let stamp = current_stamp(&snap, Some(&ws));
                                    let rev = crate::slim::live_mcp_revision();
                                    McpActionOutcome {
                                        ws: Some(ws.clone()),
                                        target_ws: None,
                                        trust_changed: Some(ws),
                                        pulse_name: None,
                                        toast: Some(
                                            "Projeto marcado como confiável para MCP.".into(),
                                        ),
                                        error: None,
                                        clear_add_form: false,
                                        add_error: None,
                                        snapshot: Some((snap, stamp, rev)),
                                    }
                                }
                                Err(err) => McpActionOutcome {
                                    ws: Some(ws),
                                    target_ws: None,
                                    trust_changed: None,
                                    pulse_name: None,
                                    toast: None,
                                    error: Some(err),
                                    clear_add_form: false,
                                    add_error: None,
                                    snapshot: None,
                                },
                            }
                        });
                    }
                }
                McpAct::LiveCmd(cmd) => {
                    if let Some(ws) = workspace.as_deref() {
                        if crate::slim::live_mcp_action(ws, cmd) {
                            self.toast("Comando enviado ao motor MCP.");
                        } else {
                            self.toast("Nenhuma conversa ativa neste projeto no momento.");
                        }
                    }
                }
                McpAct::OpenConfig(path) => reveal_in_finder(&path),
                McpAct::SubmitAdd => {
                    let name = self.mcp_ui.add_name.trim().to_string();
                    let raw = self.mcp_ui.add_target.trim().to_string();
                    let save_global = self.mcp_ui.add_global || workspace.is_none();
                    let parsed = if self.mcp_ui.add_kind == 0 {
                        split_command_line(&raw).map(|(c, a)| (Some(c), a, None))
                    } else if raw.starts_with("http://") || raw.starts_with("https://") {
                        Ok((None, Vec::new(), Some(raw)))
                    } else {
                        Err("A URL precisa começar com http:// ou https://.".into())
                    };
                    match parsed {
                        Ok((cmd, args, url)) => {
                            let ws = workspace.clone();
                            self.spawn_mcp_action(&ctx, move || {
                                match mcp_add_server(
                                    ws.as_deref(),
                                    &name,
                                    cmd,
                                    args,
                                    url,
                                    save_global,
                                ) {
                                    Ok(_) => {
                                        let target_ws = if save_global { None } else { ws.clone() };
                                        let snap = mcp_snapshot(ws.as_deref());
                                        let stamp = current_stamp(&snap, ws.as_deref());
                                        let rev = crate::slim::live_mcp_revision();
                                        McpActionOutcome {
                                            ws,
                                            target_ws,
                                            trust_changed: None,
                                            pulse_name: Some(name.clone()),
                                            toast: Some(format!(
                                                "Servidor MCP “{name}” adicionado."
                                            )),
                                            error: None,
                                            clear_add_form: true,
                                            add_error: None,
                                            snapshot: Some((snap, stamp, rev)),
                                        }
                                    }
                                    Err(err) => McpActionOutcome {
                                        ws,
                                        target_ws: None,
                                        trust_changed: None,
                                        pulse_name: None,
                                        toast: None,
                                        error: None,
                                        clear_add_form: false,
                                        add_error: Some(err),
                                        snapshot: None,
                                    },
                                }
                            });
                        }
                        Err(err) => self.mcp_ui.add_error = Some(err),
                    }
                }
            }
        }
    }
}

fn mcp_text_field(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    providers::settings_text_field(ui, p, id, text, hint, width, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_command_line_handles_quotes_and_rejects_unclosed() {
        assert_eq!(
            split_command_line("npx -y \"@org/mcp server\" --dir 'a b'"),
            Ok((
                "npx".into(),
                vec![
                    "-y".into(),
                    "@org/mcp server".into(),
                    "--dir".into(),
                    "a b".into()
                ]
            ))
        );
        assert!(split_command_line("   ").is_err());
        assert!(split_command_line("npx \"unterminated").is_err());
    }

    #[test]
    fn mcp_ui_state_detects_realtime_agent_edits_on_disk() {
        let dir = std::env::temp_dir().join(format!("slim-mcp-ui-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ui = McpUiState::default();
        assert_eq!(ui.sync_realtime(Some(&dir)), DiskChange::None);
        assert!(!ui.snapshot.entries.iter().any(|e| e.name == "agent_added"));

        // Simula o agente configurando um servidor MCP no slim.toml do projeto.
        mcp_add_server(
            Some(&dir),
            "agent_added",
            Some("uvx".into()),
            vec!["mcp-server".into()],
            None,
            false,
        )
        .unwrap();
        ui.last_poll = None;
        let change = ui.sync_realtime(Some(&dir));
        assert_ne!(
            change,
            DiskChange::None,
            "mudança no slim.toml é detectada na próxima checagem"
        );
        assert!(
            ui.snapshot
                .entries
                .iter()
                .any(|e| e.name == "agent_added" && e.enabled)
        );
        assert!(
            ui.pulses.contains_key("agent_added"),
            "servidor novo recebe pulso de destaque"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_change_distinguishes_global_vs_local_stamps() {
        let now = SystemTime::now();
        let a = [Some((1, now)), Some((2, now)), None];
        let b_local = [Some((1, now)), Some((9, now)), None];
        let b_trust = [Some((1, now)), Some((2, now)), Some((3, now))];
        let b_global = [Some((5, now)), Some((2, now)), None];
        assert_eq!(classify_stamp_change(&a, &a), DiskChange::None);
        assert_eq!(classify_stamp_change(&a, &b_local), DiskChange::LocalOnly);
        assert_eq!(classify_stamp_change(&a, &b_trust), DiskChange::LocalOnly);
        assert_eq!(classify_stamp_change(&a, &b_global), DiskChange::Global);
    }

    #[test]
    fn async_poll_ignores_stale_generation_or_other_workspace() {
        let mut ui = McpUiState::default();
        let ws_a = PathBuf::from("/tmp/ws-a");
        let ws_b = PathBuf::from("/tmp/ws-b");
        ui.snapshot_ws = Some(ws_a.clone());
        ui.loaded = true;
        ui.poll_gen = 5;
        let (tx, rx) = mpsc::channel();
        ui.poll_rx = Some(rx);
        ui.poll_inflight = true;
        tx.send(McpPollResult {
            poll_gen: 4,
            ws: Some(ws_b),
            rev: 99,
            detect_diff: true,
            snapshot: None,
            live_update: Some((HashMap::new(), true)),
        })
        .unwrap();
        let ctx = egui::Context::default();
        assert_eq!(ui.sync_realtime_async(&ctx, Some(&ws_a)), DiskChange::None);
        assert_eq!(ui.live_rev, 0);
        assert!(!ui.engine_alive);
    }

    #[test]
    fn sync_realtime_async_does_not_cancel_inflight_poll_on_same_workspace() {
        let mut ui = McpUiState::default();
        let ws_a = PathBuf::from("/tmp/ws-reg-a4-1-a");
        let ws_b = PathBuf::from("/tmp/ws-reg-a4-1-b");
        let ctx = egui::Context::default();

        assert_eq!(ui.sync_realtime_async(&ctx, Some(&ws_a)), DiskChange::None);
        assert_eq!(ui.poll_gen, 1);
        assert!(ui.poll_inflight);
        assert_eq!(ui.poll_ws.as_deref(), Some(ws_a.as_path()));

        // Mantém a sondagem pendente de forma determinística entre repaints consecutivos.
        let (_hold_tx, pending_rx) = mpsc::channel();
        ui.poll_rx = Some(pending_rx);

        for _ in 0..4 {
            assert_eq!(ui.sync_realtime_async(&ctx, Some(&ws_a)), DiskChange::None);
            assert_eq!(ui.poll_gen, 1);
            assert!(ui.poll_inflight);
            assert_eq!(ui.poll_ws.as_deref(), Some(ws_a.as_path()));
        }

        // Trocar para outro projeto cancela a sondagem anterior e inicia nova geração.
        assert_eq!(ui.sync_realtime_async(&ctx, Some(&ws_b)), DiskChange::None);
        assert_eq!(ui.poll_gen, 2);
        assert!(ui.poll_inflight);
        assert_eq!(ui.poll_ws.as_deref(), Some(ws_b.as_path()));
    }

    #[test]
    fn drain_mcp_action_invalidates_inflight_poll_and_discards_stale_snapshot() {
        let dir = crate::util::TestDir::new("mcp-drain-poll");
        let ws = dir.path().to_path_buf();
        let stale_snap = mcp_snapshot(Some(&ws));

        mcp_add_server(
            Some(&ws),
            "fresh-server",
            Some("uvx".into()),
            vec!["mcp-server".into()],
            None,
            false,
        )
        .unwrap();
        let fresh_snap = mcp_snapshot(Some(&ws));
        let fresh_stamp = current_stamp(&fresh_snap, Some(&ws));

        let mut app = App::new(Store::default(), None, None);
        let (poll_tx, poll_rx) = mpsc::channel();
        app.mcp_ui.poll_gen = 1;
        app.mcp_ui.poll_inflight = true;
        app.mcp_ui.poll_rx = Some(poll_rx);
        app.mcp_ui.poll_ws = Some(ws.clone());
        app.mcp_ui.live_views_ws = Some(ws.clone());

        poll_tx
            .send(McpPollResult {
                poll_gen: 1,
                ws: Some(ws.clone()),
                rev: 1,
                detect_diff: true,
                snapshot: Some((stale_snap.clone(), [None; 3], DiskChange::LocalOnly)),
                live_update: None,
            })
            .unwrap();

        let (act_tx, act_rx) = mpsc::channel();
        app.mcp_ui.action_inflight = true;
        app.mcp_ui.action_rx = Some(act_rx);
        act_tx
            .send(McpActionOutcome {
                ws: Some(ws.clone()),
                target_ws: Some(ws.clone()),
                trust_changed: None,
                pulse_name: Some("fresh-server".into()),
                toast: None,
                error: None,
                clear_add_form: false,
                add_error: None,
                snapshot: Some((fresh_snap, fresh_stamp, 1)),
            })
            .unwrap();

        app.drain_mcp_action(Some(&ws));
        assert_eq!(app.mcp_ui.poll_gen, 2);
        assert!(!app.mcp_ui.poll_inflight);
        assert!(app.mcp_ui.poll_rx.is_none());
        assert!(app.mcp_ui.poll_ws.is_none());
        assert!(
            app.mcp_ui
                .snapshot
                .entries
                .iter()
                .any(|e| e.name == "fresh-server")
        );

        // Mesmo que um resultado tardio com a geração antiga chegue, ele é descartado.
        let (late_tx, late_rx) = mpsc::channel();
        app.mcp_ui.poll_rx = Some(late_rx);
        late_tx
            .send(McpPollResult {
                poll_gen: 1,
                ws: Some(ws.clone()),
                rev: 1,
                detect_diff: true,
                snapshot: Some((stale_snap, [None; 3], DiskChange::LocalOnly)),
                live_update: None,
            })
            .unwrap();
        let ctx = egui::Context::default();
        assert_eq!(
            app.mcp_ui.sync_realtime_async(&ctx, Some(&ws)),
            DiskChange::None
        );
        assert!(
            app.mcp_ui
                .snapshot
                .entries
                .iter()
                .any(|e| e.name == "fresh-server")
        );
    }

    #[test]
    fn chrome_devtools_mcp_bootstraps_globally_once_and_fits_awareness_line() {
        struct EnvGuard {
            prev: Option<std::ffi::OsString>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.prev.take() {
                    Some(v) => unsafe { std::env::set_var("SLIM_CONFIG_FILE", v) },
                    None => unsafe { std::env::remove_var("SLIM_CONFIG_FILE") },
                }
            }
        }
        let dir = crate::util::TestDir::new("mcp-bootstrap");
        let tmp_cfg = dir.path().join("slim.toml");
        let _env = EnvGuard {
            prev: std::env::var_os("SLIM_CONFIG_FILE"),
        };
        // SAFETY: teste isolado; `EnvGuard` restaura `SLIM_CONFIG_FILE` mesmo em caso de panic.
        unsafe { std::env::set_var("SLIM_CONFIG_FILE", &tmp_cfg) };

        let mut settings = crate::store::Settings::default();
        assert!(!settings.chrome_devtools_mcp_bootstrapped);
        assert!(ensure_chrome_devtools_mcp_global(&mut settings));
        assert!(settings.chrome_devtools_mcp_bootstrapped);

        let snap = mcp_snapshot(None);
        let entry = snap
            .entries
            .iter()
            .find(|e| e.name == CHROME_DEVTOOLS_MCP_NAME)
            .expect("chrome-devtools deve existir no slim.toml global");
        assert_eq!(entry.scope, McpScope::Global);
        assert_eq!(entry.transport, "stdio");
        assert!(entry.enabled);
        assert_eq!(
            entry.description.as_deref(),
            Some(CHROME_DEVTOOLS_MCP_DESCRIPTION)
        );

        let awareness_line = format!(
            "- {} (ready, 32 tools): {}",
            CHROME_DEVTOOLS_MCP_NAME, CHROME_DEVTOOLS_MCP_DESCRIPTION
        );
        assert!(
            awareness_line.chars().count() <= 250,
            "linha de consciência não deve ser truncada: {}",
            awareness_line.chars().count()
        );

        // Se a pessoa remover depois, o bootstrap não readiciona.
        assert!(
            mcp_remove_server(None, CHROME_DEVTOOLS_MCP_NAME, McpScope::Global).expect("remove")
        );
        assert!(!ensure_chrome_devtools_mcp_global(&mut settings));
        let snap2 = mcp_snapshot(None);
        assert!(
            !snap2
                .entries
                .iter()
                .any(|e| e.name == CHROME_DEVTOOLS_MCP_NAME)
        );
    }
}
