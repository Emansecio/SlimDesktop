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

fn stat_of(path: Option<&Path>) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path?).ok()?;
    Some((m.len(), m.modified().ok()?))
}

fn current_stamp(snap: &McpConfigSnapshot, workspace: Option<&Path>) -> FileStamp {
    let global = slim_cli::global_config_path();
    let project = workspace.map(slim_cli::project_config_path);
    let trust = snap.trust_path.as_deref();
    [
        stat_of(global.as_deref()),
        stat_of(project.as_deref()),
        stat_of(trust),
    ]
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

impl McpUiState {
    /// Reseta a seleção automática de projeto quando o diálogo de Configurações abre.
    pub(super) fn on_open(&mut self, active_pid: Option<u64>) {
        if !self.global_only {
            self.project_id = active_pid;
        }
        self.last_poll = None;
        self.action_error = None;
    }

    fn reload(&mut self, workspace: Option<&Path>, detect_diff: bool) {
        let prev: HashMap<(String, McpScope), (bool, String, bool)> = if detect_diff && self.loaded
        {
            self.snapshot
                .entries
                .iter()
                .map(|e| {
                    (
                        (e.name.clone(), e.scope),
                        (e.enabled, e.target.clone(), e.untrusted),
                    )
                })
                .collect()
        } else {
            HashMap::new()
        };

        let next = mcp_snapshot(workspace);
        if detect_diff && self.loaded {
            let now = Instant::now();
            for e in &next.entries {
                let key = (e.name.clone(), e.scope);
                let cur = (e.enabled, e.target.clone(), e.untrusted);
                if prev.get(&key) != Some(&cur) {
                    self.pulses.insert(e.name.clone(), now);
                }
            }
        }
        self.stamp = current_stamp(&next, workspace);
        self.snapshot = next;
        self.snapshot_ws = workspace.map(Path::to_path_buf);
        self.loaded = true;
        self.last_poll = Some(Instant::now());
        self.live_rev = crate::slim::live_mcp_revision();
    }

    /// Confere mudanças em disco (configuração editada pelo agente) ou eventos dos motores vivos.
    /// Devolve `true` quando houve mudança externa no disco (para recarregar motores ativos).
    fn sync_realtime(&mut self, workspace: Option<&Path>) -> bool {
        let ws_changed = self.snapshot_ws.as_deref() != workspace;
        let rev_now = crate::slim::live_mcp_revision();
        if !self.loaded || ws_changed {
            self.reload(workspace, false);
            return false;
        }
        let mut disk_changed = false;
        if self.last_poll.is_none_or(|t| t.elapsed() >= POLL_EVERY) {
            self.last_poll = Some(Instant::now());
            let stamp_now = current_stamp(&self.snapshot, workspace);
            if stamp_now != self.stamp {
                self.reload(workspace, true);
                disk_changed = true;
            }
        }
        if rev_now != self.live_rev {
            self.live_rev = rev_now;
            // Também relê o disco caso o motor tenha salvo algo via `/mcp add` / `/mcp enable`.
            let stamp_now = current_stamp(&self.snapshot, workspace);
            if stamp_now != self.stamp {
                self.reload(workspace, true);
            }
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
    if let Some(v) = live {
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
        return match v.status {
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
        };
    }
    (
        true,
        p.success,
        false,
        "Ativo (conecta ao iniciar conversa)".into(),
        None,
    )
}

impl App {
    pub(super) fn settings_mcp(&mut self, ui: &mut Ui) {
        let p = self.theme.palette;

        // Resolve o projeto alvo (por padrão o projeto atual da conversa/sidebar).
        let projects: Vec<(u64, String, PathBuf)> = self
            .store
            .projects
            .iter()
            .map(|pr| (pr.id, pr.name.clone(), pr.path.clone()))
            .collect();
        if !self.mcp_ui.global_only {
            let valid = self
                .mcp_ui
                .project_id
                .is_some_and(|id| projects.iter().any(|(pid, _, _)| *pid == id));
            if !valid {
                self.mcp_ui.project_id = self
                    .selected_project_id()
                    .or_else(|| projects.first().map(|(id, _, _)| *id));
            }
        }
        let active_project = if self.mcp_ui.global_only {
            None
        } else {
            self.mcp_ui
                .project_id
                .and_then(|id| projects.iter().find(|(pid, _, _)| *pid == id).cloned())
        };
        let workspace: Option<PathBuf> = active_project.as_ref().map(|(_, _, path)| path.clone());

        // Atualização em tempo real: observa alterações no disco (ex.: agente editando slim.toml) e eventos do motor.
        if self.mcp_ui.sync_realtime(workspace.as_deref()) {
            crate::slim::reload_live_mcp_async(workspace.clone());
        }
        // Mantém a verificação em tempo real viva enquanto a aba MCP estiver aberta (custo: 2-3 stat/350ms).
        if !self.mcp_ui.pulses.is_empty() {
            self.mcp_ui
                .pulses
                .retain(|_, t| t.elapsed().as_secs_f32() < PULSE_FOR);
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else {
            ui.ctx().request_repaint_after(POLL_EVERY);
        }

        let live_views: HashMap<String, McpServerView> = workspace
            .as_deref()
            .map(|ws| {
                crate::slim::live_mcp_servers(ws)
                    .into_iter()
                    .map(|v| (v.name.clone(), v))
                    .collect()
            })
            .unwrap_or_default();
        let engine_alive = workspace
            .as_deref()
            .is_some_and(crate::slim::has_live_engine);

        let mut acts: Vec<McpAct> = Vec::new();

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
                // O escopo ao lado: de qual projeto mostrar os servidores locais junto dos globais.
                if !projects.is_empty() {
                    let scope_label = match &active_project {
                        Some((_, name, _)) => elide_chars(name, 24),
                        None => "Somente globais".to_string(),
                    };
                    let resp = Btn::new(&scope_label, Kind::Ghost).small().icon("📁", p.text2).chevron().show(ui, &p).on_hover_text("Escolhe de qual projeto mostrar os servidores MCP locais junto dos globais");
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.set_width(ACTION_MENU_W);
                        ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                        for (pid, name, path) in &projects {
                            let on =
                                !self.mcp_ui.global_only && self.mcp_ui.project_id == Some(*pid);
                            let desc = path.display().to_string();
                            if pick_row(ui, &p, Some(("📁", p.text2)), name, &desc, on).clicked()
                            {
                                self.mcp_ui.global_only = false;
                                self.mcp_ui.project_id = Some(*pid);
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
                            self.mcp_ui.global_only = true;
                            self.mcp_ui.add_global = true;
                        }
                    });
                }
            },
        );

        // Erro de leitura ou de ação recente.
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
        providers::reveal(ui, Id::unique("mcp-add-form"), add_open, |ui| {
            option_group(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(RichText::new("Novo servidor MCP").font(theme::medium(theme::FS_UI)));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Nome").size(theme::FS_SMALL).color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let w = ui.available_width().clamp(160.0, 320.0);
                        mcp_text_field(
                            ui,
                            &p,
                            Id::unique("mcp-add-name"),
                            &mut self.mcp_ui.add_name,
                            "ex.: github, postgres, docs",
                            w,
                        );
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Transporte")
                            .size(theme::FS_SMALL)
                            .color(p.text2),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.allocate_ui(Vec2::new(260.0, 32.0), |ui| {
                            if let Some(i) = fit_segmented(
                                ui,
                                &p,
                                Id::unique("mcp-add-kind"),
                                &["Comando (stdio)", "URL (HTTP)"],
                                self.mcp_ui.add_kind,
                                0.0,
                                |_, _, _, _| {},
                            ) {
                                self.mcp_ui.add_kind = i;
                                self.mcp_ui.add_error = None;
                            }
                        });
                    });
                });
                let (field_lbl, field_hint) = if self.mcp_ui.add_kind == 0 {
                    (
                        "Comando",
                        "npx -y @modelcontextprotocol/server-filesystem .",
                    )
                } else {
                    ("Endereço", "https://mcp.exemplo.com/mcp")
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(field_lbl)
                            .size(theme::FS_SMALL)
                            .color(p.text2),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let w = ui.available_width().clamp(160.0, 320.0);
                        mcp_text_field(
                            ui,
                            &p,
                            Id::unique("mcp-add-target"),
                            &mut self.mcp_ui.add_target,
                            field_hint,
                            w,
                        );
                    });
                });
                if workspace.is_some() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Onde salvar")
                                .size(theme::FS_SMALL)
                                .color(p.text2),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.allocate_ui(Vec2::new(220.0, 32.0), |ui| {
                                let sel = usize::from(self.mcp_ui.add_global);
                                if let Some(i) = fit_segmented(
                                    ui,
                                    &p,
                                    Id::unique("mcp-add-scope"),
                                    &["Este projeto", "Global"],
                                    sel,
                                    0.0,
                                    |_, _, _, _| {},
                                ) {
                                    self.mcp_ui.add_global = i == 1;
                                }
                            });
                        });
                    });
                }
                if let Some(err) = &self.mcp_ui.add_error {
                    providers::error_line_with(ui, &p, err, p.danger, false);
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ready = !self.mcp_ui.add_name.trim().is_empty()
                            && !self.mcp_ui.add_target.trim().is_empty();
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                Btn::new("Salvar servidor", Kind::Primary)
                                    .small()
                                    .show(ui, &p)
                                    .clicked()
                            })
                            .inner
                        {
                            acts.push(McpAct::SubmitAdd);
                        }
                        if Btn::new("Cancelar", Kind::Ghost)
                            .small()
                            .show(ui, &p)
                            .clicked()
                        {
                            self.mcp_ui.add_open = false;
                            self.mcp_ui.add_error = None;
                        }
                    });
                });
            });
            ui.add_space(theme::SPACE_L);
        });

        // Aviso de confiança quando existem servidores definidos no projeto ainda não confiável.
        let has_untrusted = self
            .mcp_ui
            .snapshot
            .entries
            .iter()
            .any(|e| e.untrusted && e.enabled);
        if has_untrusted && let Some((_, proj_name, _)) = &active_project {
            option_group(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), "alert", 15.0, p.warning);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(format!("Servidores locais de “{proj_name}” aguardam confiança")).font(theme::medium(theme::FS_SMALL)));
                        ui.add(egui::Label::new(RichText::new("Por segurança, servidores definidos no slim.toml do projeto só iniciam após você confiar na pasta.").size(theme::FS_CAPTION).color(p.text3)).wrap());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Btn::new("Confiar neste projeto", Kind::Secondary).small().show(ui, &p).clicked() {
                            acts.push(McpAct::TrustProject(true));
                        }
                    });
                });
            });
            ui.add_space(theme::SPACE_L);
        }

        // Separa servidores locais do projeto e globais.
        let entries = self.mcp_ui.snapshot.entries.clone();
        let proj_entries: Vec<&McpConfigEntry> = entries
            .iter()
            .filter(|e| e.scope == McpScope::Project)
            .collect();
        let global_entries: Vec<&McpConfigEntry> = entries
            .iter()
            .filter(|e| e.scope == McpScope::Global)
            .collect();

        if entries.is_empty() {
            option_group(ui, |ui| {
                ui.add_space(theme::SPACE_M);
                ui.vertical_centered(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    paint_icon(ui.painter(), ir.center(), "plug", 22.0, p.text3);
                    ui.add_space(theme::SPACE_S);
                    ui.label(RichText::new("Nenhum servidor MCP configurado").font(theme::medium(theme::FS_UI)));
                    ui.add_space(theme::SPACE_XS);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Adicione um servidor acima, use /mcp add no chat ou peça ao próprio agente para configurar um MCP — ele aparece aqui na hora.")
                                .size(theme::FS_SMALL)
                                .color(p.text3),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(theme::SPACE_M);
            });
        } else {
            let draw_group = |ui: &mut Ui,
                              title: &str,
                              group: &[&McpConfigEntry],
                              cfg_path: Option<&PathBuf>,
                              acts: &mut Vec<McpAct>,
                              mcp_ui: &McpUiState| {
                if group.is_empty() {
                    return;
                }
                settings_group(ui, &p, title);
                option_group(ui, |ui| {
                    for (n, entry) in group.iter().enumerate() {
                        if n > 0 {
                            providers::hairline(ui, &p);
                        }
                        let live = live_views.get(&entry.name);
                        let pulse = mcp_ui.pulse_of(&entry.name);
                        let (ok, color, busy, status_word, err_detail) =
                            live_status_summary(entry, live, &p);
                        let needs_auth = live.is_some_and(|v| v.status == McpStatusView::NeedsAuth);
                        let ask_left = mcp_ui
                            .ask_remove
                            .as_ref()
                            .filter(|(nm, sc, _)| nm == &entry.name && *sc == entry.scope)
                            .and_then(|(_, _, t)| providers::CONFIRM_FOR.checked_sub(t.elapsed()));

                        let glow = ui.painter().add(egui::Shape::Noop);
                        let row = ui.horizontal(|ui| {
                            ui.set_min_height(theme::ROW_H_DESC);
                            let (tile, _) = ui.allocate_exact_size(
                                Vec2::splat(providers::SETTINGS_TILE),
                                Sense::hover(),
                            );
                            let icon_c = if entry.enabled && entry.invalid.is_none() {
                                p.ink
                            } else {
                                p.text3
                            };
                            providers::settings_tile(ui, tile, &p, pulse, |painter| {
                                paint_icon(painter, tile.center(), "plug", 16.0, icon_c);
                            });
                            ui.add_space(theme::SPACE_XS);
                            // Duas linhas em toda entrada: nome e etiquetas; estado e o comando (ou o
                            // erro). A descrição e o erro inteiro ficam na dica.
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = theme::SPACE_XXS;
                                let head = ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = theme::SPACE_S;
                                    ui.label(
                                        RichText::new(&entry.name)
                                            .font(theme::medium(theme::FS_UI)),
                                    );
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
                                    providers::status_mark(ui, ok, color, busy, &p);
                                    ui.label(
                                        RichText::new(&status_word).size(theme::FS_SMALL).color(
                                            if color == p.danger || color == p.warning {
                                                color
                                            } else {
                                                p.text2
                                            },
                                        ),
                                    );
                                    if let Some(err) = &err_detail {
                                        let full = live
                                            .and_then(|v| v.error.as_deref())
                                            .map_or(err.as_str(), str::trim);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(err)
                                                    .size(theme::FS_CAPTION)
                                                    .color(p.danger),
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
                                if let Some(left) = ask_left {
                                    ui.ctx().request_repaint_after(left);
                                    if Btn::new("Confirmar", Kind::Danger)
                                        .small()
                                        .show(ui, &p)
                                        .on_hover_text("Remove este servidor do slim.toml")
                                        .clicked()
                                    {
                                        acts.push(McpAct::Remove(entry.name.clone(), entry.scope));
                                    }
                                } else {
                                    let dots = icon_button(ui, "⋯", "Mais opções", &p);
                                    egui::Popup::menu(&dots).show(|ui| {
                                        ui.set_width(ACTION_MENU_W);
                                        if engine_alive
                                            && entry.enabled
                                            && !entry.untrusted
                                            && entry.invalid.is_none()
                                        {
                                            if pick_row(
                                                ui,
                                                &p,
                                                Some(("↻", p.text2)),
                                                "Reconectar",
                                                "Reinicia a conexão com o servidor",
                                                false,
                                            )
                                            .clicked()
                                            {
                                                acts.push(McpAct::LiveCmd(
                                                    UiCommand::McpReconnect {
                                                        name: entry.name.clone(),
                                                    },
                                                ));
                                            }
                                            if pick_row(
                                                ui,
                                                &p,
                                                Some(("✓", p.text2)),
                                                "Testar ferramentas",
                                                "Confere se o servidor responde",
                                                false,
                                            )
                                            .clicked()
                                            {
                                                acts.push(McpAct::LiveCmd(UiCommand::McpTest {
                                                    name: entry.name.clone(),
                                                }));
                                            }
                                            if needs_auth
                                                && pick_row(
                                                    ui,
                                                    &p,
                                                    Some(("key", p.warning)),
                                                    "Entrar (OAuth)",
                                                    "Abre a página de login no navegador",
                                                    false,
                                                )
                                                .clicked()
                                            {
                                                acts.push(McpAct::LiveCmd(UiCommand::McpLogin {
                                                    name: entry.name.clone(),
                                                    redirect_url: None,
                                                }));
                                            }
                                            menu_rule(ui, &p);
                                        }
                                        if let Some(path) = cfg_path
                                            && pick_row(
                                                ui,
                                                &p,
                                                Some(("📂", p.text2)),
                                                "Mostrar slim.toml no Finder",
                                                "",
                                                false,
                                            )
                                            .clicked()
                                        {
                                            acts.push(McpAct::OpenConfig(path.clone()));
                                        }
                                        if menu_danger(ui, &p, "🗑", "Remover")
                                            .on_hover_text(
                                                "Pede confirmação antes de apagar do slim.toml",
                                            )
                                            .clicked()
                                        {
                                            acts.push(McpAct::AskRemove(
                                                entry.name.clone(),
                                                entry.scope,
                                            ));
                                        }
                                    });
                                }
                                if entry.invalid.is_none() {
                                    let tip = if entry.enabled {
                                        "Desativar este servidor MCP"
                                    } else {
                                        "Ativar este servidor MCP"
                                    };
                                    if switch(ui, &p, entry.enabled, tip).clicked() {
                                        acts.push(McpAct::Toggle(
                                            entry.name.clone(),
                                            entry.scope,
                                            !entry.enabled,
                                        ));
                                    }
                                }
                                if needs_auth
                                    && engine_alive
                                    && Btn::new("Entrar", Kind::Secondary)
                                        .small()
                                        .show(ui, &p)
                                        .clicked()
                                {
                                    acts.push(McpAct::LiveCmd(UiCommand::McpLogin {
                                        name: entry.name.clone(),
                                        redirect_url: None,
                                    }));
                                }
                            });
                        });
                        if pulse > 0.0 {
                            let r = row.response.rect.expand2(Vec2::new(8.0, 3.0));
                            ui.painter().set(
                                glow,
                                egui::Shape::rect_filled(
                                    r,
                                    CornerRadius::same(theme::BUTTON_RADIUS),
                                    p.success.gamma_multiply(0.10 * pulse),
                                ),
                            );
                        }
                    }
                });
                ui.add_space(GROUP_GAP);
            };

            let proj_title = match &active_project {
                Some((_, name, _)) => format!("Projeto · {name}"),
                None => "Projeto".to_string(),
            };
            draw_group(
                ui,
                &proj_title,
                &proj_entries,
                self.mcp_ui.snapshot.project_path.as_ref(),
                &mut acts,
                &self.mcp_ui,
            );
            draw_group(
                ui,
                "Globais (todos os projetos)",
                &global_entries,
                self.mcp_ui.snapshot.global_path.as_ref(),
                &mut acts,
                &self.mcp_ui,
            );
        }

        // Rodapé informativo discreto com caminho dos arquivos de configuração.
        let mut shown_paths: HashSet<PathBuf> = HashSet::new();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 4.0);
            if let Some(path) = self.mcp_ui.snapshot.project_path.clone()
                && self.fs_kind(&path) != super::FsKind::Missing
                && shown_paths.insert(path.clone())
                && text_link(ui, "Abrir slim.toml do projeto", theme::FS_CAPTION, &p).clicked()
            {
                acts.push(McpAct::OpenConfig(path));
            }
            if let Some(path) = self.mcp_ui.snapshot.global_path.clone()
                && self.fs_kind(&path) != super::FsKind::Missing
                && shown_paths.insert(path.clone())
                && text_link(ui, "Abrir slim.toml global", theme::FS_CAPTION, &p).clicked()
            {
                acts.push(McpAct::OpenConfig(path));
            }
        });

        // Aplica ações disparadas neste quadro.
        for act in acts {
            self.mcp_ui.action_error = None;
            match act {
                McpAct::Toggle(name, scope, enabled) => {
                    self.mcp_ui.ask_remove = None;
                    match mcp_set_enabled(workspace.as_deref(), &name, scope, enabled) {
                        Ok(()) => {
                            self.mcp_ui.pulses.insert(name.clone(), Instant::now());
                            self.mcp_ui.reload(workspace.as_deref(), false);
                            let target_ws = (scope == McpScope::Project)
                                .then_some(workspace.as_deref())
                                .flatten()
                                .map(Path::to_path_buf);
                            crate::slim::reload_live_mcp_async(target_ws);
                            let state = if enabled { "ativado" } else { "desativado" };
                            self.toast(format!("MCP “{name}” {state}."));
                        }
                        Err(err) => {
                            self.mcp_ui.action_error =
                                Some(format!("Não consegui atualizar “{name}”: {err}"))
                        }
                    }
                }
                McpAct::AskRemove(name, scope) => {
                    self.mcp_ui.ask_remove = Some((name, scope, Instant::now()));
                }
                McpAct::Remove(name, scope) => {
                    self.mcp_ui.ask_remove = None;
                    match mcp_remove_server(workspace.as_deref(), &name, scope) {
                        Ok(_) => {
                            self.mcp_ui.reload(workspace.as_deref(), false);
                            let target_ws = (scope == McpScope::Project)
                                .then_some(workspace.as_deref())
                                .flatten()
                                .map(Path::to_path_buf);
                            crate::slim::reload_live_mcp_async(target_ws);
                            self.toast(format!("MCP “{name}” removido."));
                        }
                        Err(err) => {
                            self.mcp_ui.action_error =
                                Some(format!("Não consegui remover “{name}”: {err}"))
                        }
                    }
                }
                McpAct::TrustProject(trusted) => {
                    if let Some(ws) = workspace.as_deref() {
                        match mcp_set_project_trust(ws, trusted) {
                            Ok(()) => {
                                self.mcp_ui.reload(Some(ws), true);
                                crate::slim::notify_project_trust_changed(ws);
                                self.toast("Projeto marcado como confiável para MCP.");
                            }
                            Err(err) => self.mcp_ui.action_error = Some(err),
                        }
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
                    match parsed.and_then(|(cmd, args, url)| {
                        mcp_add_server(
                            workspace.as_deref(),
                            &name,
                            cmd,
                            args,
                            url,
                            save_global,
                        )
                    }) {
                        Ok(_) => {
                            let scope_ws = if save_global {
                                None
                            } else {
                                workspace.clone()
                            };
                            self.mcp_ui.add_open = false;
                            self.mcp_ui.add_name.clear();
                            self.mcp_ui.add_target.clear();
                            self.mcp_ui.add_error = None;
                            self.mcp_ui.pulses.insert(name.clone(), Instant::now());
                            self.mcp_ui.reload(workspace.as_deref(), false);
                            crate::slim::reload_live_mcp_async(scope_ws);
                            self.toast(format!("Servidor MCP “{name}” adicionado."));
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
        assert!(!ui.sync_realtime(Some(&dir)));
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
        assert!(
            ui.sync_realtime(Some(&dir)),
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
