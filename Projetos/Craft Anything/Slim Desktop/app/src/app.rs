//! A janela: sidebar com Projetos e sessões, conversa com o agente e painel do projeto.

use crate::agent::{
    self, AgentEvent, AgentKind, AskKind, Autonomy, Reply, RunHandle, RunRequest, fmt_ms, fmt_secs,
};
use crate::backdrop::{AgentBackdropState, BackdropBeat, BackdropState};
pub(in crate::app) use crate::fmt::{fmt_tokens, plural, step_took};
use crate::store::{self, BackdropBlur, BackdropScope, Msg, Project, SortOrder, Store, ThemePref};
pub(in crate::app) use crate::text_util::{elide_chars, elide_middle};
use crate::theme::{self, Palette};
pub(in crate::app) use crate::util::{open_in_file_manager, open_url, reveal_in_finder, text_sig};
use crate::watchdog::Watch;
use crate::workspace::{self, Change, Entry};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Key, Layout, Margin, RichText, Sense, Stroke,
    TextEdit, Ui, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod assist;
mod bg;
mod ids;
mod lanes;
pub(crate) mod mcp;
mod minimap;
mod prompt_audit;
mod providers;
mod review;
mod subagents;
mod swarm;
mod swarm_panel;
mod term_extras;
mod timeline_polish;

use prompt_audit::PROMPT_AUDIT_COMMAND;
use subagents::SUBAGENTS_COMMAND;

mod composer;
mod dialogs;
#[cfg(test)]
mod perf_tests;
mod run;
mod settings;
mod sidebar;
mod steps;
#[cfg(test)]
mod tests;
mod transcript;
mod widgets;
mod ws;

pub(crate) use dialogs::ToastIcon;
#[cfg(test)]
pub(in crate::app) use run::{apply_event, tool_may_mutate_workspace};
pub(crate) use widgets::composer_id;
pub(in crate::app) use {composer::*, dialogs::*, settings::*, steps::*, widgets::*, ws::*};

use swarm::{SWARM_COMMAND, SWARM_POLL};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsTab {
    Files,
    Changes,
    Terminal,
    Context,
    /// Os subagentes avulsos da conversa aberta (só aparece quando ela tem algum).
    Subagents,
}

impl WsTab {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            WsTab::Files => "Arquivos",
            WsTab::Changes => "Diffs",
            WsTab::Terminal => "Terminal",
            WsTab::Context => "Contexto",
            WsTab::Subagents => "Subagentes",
        }
    }

    /// O ícone da superfície no seletor do painel direito.
    pub(in crate::app) fn icon(self) -> &'static str {
        match self {
            WsTab::Files => "📁",
            WsTab::Changes => "⇄",
            WsTab::Terminal => ">_",
            WsTab::Context => "dot-ring",
            WsTab::Subagents => "◇",
        }
    }

    pub(in crate::app) fn shortcut(self) -> &'static str {
        match self {
            WsTab::Files => "⌘⇧1",
            WsTab::Changes => "⌘⇧2",
            WsTab::Terminal => "⌘⇧3",
            WsTab::Subagents => "⌘⇧4",
            WsTab::Context => "⌘⇧5",
        }
    }

    /// Tecla única exibida e aceita quando o seletor "Abrir painel" está aberto.
    pub(in crate::app) fn surface_key(self) -> &'static str {
        match self {
            WsTab::Terminal => "T",
            WsTab::Files => "F",
            WsTab::Changes => "D",
            WsTab::Context => "C",
            WsTab::Subagents => "A",
        }
    }
}

/// Superfície exibida dentro da barra lateral direita unificada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RightSurface {
    Ws(WsTab),
    Swarm,
}

impl RightSurface {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            RightSurface::Ws(t) => t.label(),
            RightSurface::Swarm => "Swarm",
        }
    }

    pub(in crate::app) fn icon(self) -> &'static str {
        match self {
            RightSurface::Ws(t) => t.icon(),
            RightSurface::Swarm => "swarm",
        }
    }

    pub(in crate::app) fn surface_key(self) -> &'static str {
        match self {
            RightSurface::Ws(t) => t.surface_key(),
            RightSurface::Swarm => "S",
        }
    }

    pub(in crate::app) fn shortcut(self) -> &'static str {
        match self {
            RightSurface::Ws(t) => t.shortcut(),
            RightSurface::Swarm => "",
        }
    }
}

/// Superfícies padrão do painel direito, na ordem em que aparecem no seletor.
pub(in crate::app) const WS_TABS: [WsTab; 4] = [
    WsTab::Terminal,
    WsTab::Files,
    WsTab::Changes,
    WsTab::Context,
];
pub(in crate::app) const WS_TABS_H: f32 = theme::BUTTON_HEIGHT_SM;

pub(in crate::app) enum Dialog {
    NewProject {
        name: String,
        path: String,
        agent: AgentKind,
        autonomy: Autonomy,
        error: String,
    },
    EditProject {
        id: u64,
        name: String,
        path: String,
        agent: AgentKind,
        model: String,
        provider: String,
        autonomy: Autonomy,
        error: String,
    },
    RenameSession {
        id: u64,
        title: String,
        focus: bool,
    },
    RemoveProject {
        id: u64,
    },
    DeleteSession {
        id: u64,
    },
    /// Tirar um agente do swarm; `lose` diz o que se perde.
    RemoveAgent {
        swarm: String,
        name: String,
        lose: String,
    },
    Settings,
    /// Paleta rápida de ações, sessões e configurações (⌘ P).
    CommandPalette {
        query: String,
        focus: bool,
    },
    /// Fechar o app com comandos em segundo plano, subagentes ou swarms ativos (eles param junto).
    CloseApp {
        jobs: usize,
        subagents: usize,
        swarms: usize,
    },
    /// Voltar a conversa e (opcionalmente) o disco para o início de um turno.
    RewindTurn {
        sid: u64,
        msg_idx: usize,
        first_seq: u64,
        prompt: String,
        has_checkpoint: bool,
        restore_files: bool,
        preview: Option<(usize, usize)>,
        error: String,
    },
}

/// Sessão do Slim que precisa de recuperação para continuar (ver `App::recover_card`).
pub(in crate::app) struct Recover {
    pub(in crate::app) kind: crate::slim::Recovery,
    /// A mensagem que não foi, para mandar de novo depois (um comando a pessoa repete).
    pub(in crate::app) resend: Option<String>,
    /// "Recuperar" clicado com trabalho pendente: falta confirmar o abandono.
    pub(in crate::app) confirm: bool,
    /// A recuperação rodando fora da tela.
    pub(in crate::app) rx: bg::BgSlot<Result<(), String>>,
}

/// O que foi desenhado no último quadro (o --self-test confere a interface por aqui).
#[derive(Default, Clone)]
pub struct Drawn {
    pub sidebar: bool,
    pub project_rows: usize,
    pub session_rows: usize,
    pub header: bool,
    pub composer: bool,
    pub messages: usize,
    pub workspace: bool,
}

pub(in crate::app) type DiffReadResult = (String, bool, Result<workspace::Diff, String>);
pub(in crate::app) type PngDecodeResult = (u64, PathBuf, u64, Option<egui::ColorImage>);
pub(in crate::app) type WorkGroupKey = (u64, usize, usize, bool, bool, usize);
pub(in crate::app) type WorkGroupValue = (
    u64,
    std::rc::Rc<[bool]>,
    std::rc::Rc<[(usize, SmartGroup)]>,
    String,
);
pub(in crate::app) type SkillsList = std::sync::Arc<Vec<(String, String)>>;
pub(in crate::app) type FindHitsCache = (u64, u64, usize, String, std::rc::Rc<[usize]>);

/// Estado ortogonal de UI associado a uma sessão aberta (agrupado para limpeza sem vazamentos).
pub(in crate::app) struct SessionUi {
    pub(in crate::app) tray_open: Option<TrayPart>,
    pub(in crate::app) chat_pinned: bool,
    pub(in crate::app) chat_scroll_prev: Option<(f32, f32)>,
    pub(in crate::app) live_weighted_synced: u64,
    pub(in crate::app) live_subagent_synced: u64,
    pub(in crate::app) jobs_dismissed: HashSet<String>,
    pub(in crate::app) jobs_show_done: bool,
    pub(in crate::app) mode_hint: Option<ModeTransitionHint>,
    pub(in crate::app) handoff: Option<PendingHandoff>,
    pub(in crate::app) pending_mode_marker: Option<Autonomy>,
    pub(in crate::app) context_notice_dismissed: Option<u8>,
}

impl Default for SessionUi {
    fn default() -> Self {
        Self {
            tray_open: None,
            chat_pinned: true,
            chat_scroll_prev: None,
            live_weighted_synced: 0,
            live_subagent_synced: 0,
            jobs_dismissed: HashSet::new(),
            jobs_show_done: false,
            mode_hint: None,
            handoff: None,
            pending_mode_marker: None,
            context_notice_dismissed: None,
        }
    }
}

pub(in crate::app) struct FilePreview {
    pub(in crate::app) file: Option<PathBuf>,
    /// Linhas do arquivo aberto, ou o aviso de que não há o que mostrar (binário, sem acesso).
    pub(in crate::app) lines: Result<Vec<String>, String>,
    /// "120 linhas, 4,2 KB".
    pub(in crate::app) meta: String,
    /// Prévia de imagem (PNG) quando o arquivo selecionado é imagem.
    pub(in crate::app) image: Option<(egui::TextureHandle, [usize; 2])>,
    /// Decodificação assíncrona de PNG fora da thread da UI.
    pub(in crate::app) image_rx: bg::BgSlot<PngDecodeResult>,
    pub(in crate::app) image_gen: u64,
    /// Auto-reload do arquivo aberto: `(modified, len)` e linhas destacadas após mudança em disco.
    pub(in crate::app) stamp: Option<(std::time::SystemTime, u64)>,
    pub(in crate::app) reload_at: Option<Instant>,
    pub(in crate::app) changed_lines: HashSet<usize>,
    pub(in crate::app) highlight_until: Option<Instant>,
    /// Seleção interativa de intervalo de linhas na prévia do arquivo (`0-based`).
    pub(in crate::app) sel_anchor: Option<usize>,
    pub(in crate::app) sel_range: Option<(usize, usize)>,
}

impl Default for FilePreview {
    fn default() -> Self {
        Self {
            file: None,
            lines: Ok(Vec::new()),
            meta: String::new(),
            image: None,
            image_rx: bg::BgSlot::default(),
            image_gen: 0,
            stamp: None,
            reload_at: None,
            changed_lines: HashSet::new(),
            highlight_until: None,
            sel_anchor: None,
            sel_range: None,
        }
    }
}

pub(in crate::app) struct DiffView {
    pub(in crate::app) file: Option<String>,
    /// O diff lido, ou o texto do git quando não há trecho para mostrar.
    pub(in crate::app) diff: Result<workspace::Diff, String>,
    /// Diff sendo lido (e interpretado) fora da tela: `(arquivo, staged, diff ou texto)`.
    pub(in crate::app) rx: bg::BgSlot<DiffReadResult>,
    /// Diff aberto refere-se às alterações preparadas (`--cached`) ou não preparadas.
    pub(in crate::app) staged: bool,
    /// Navegação entre hunks no diff aberto.
    pub(in crate::app) hunk_idx: usize,
    pub(in crate::app) scroll_to_hunk: Option<usize>,
}

impl Default for DiffView {
    fn default() -> Self {
        Self {
            file: None,
            diff: Ok(workspace::Diff::default()),
            rx: bg::BgSlot::default(),
            staged: false,
            hunk_idx: 0,
            scroll_to_hunk: None,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct ChangesView {
    pub(in crate::app) changes: Option<std::rc::Rc<Vec<Change>>>,
    /// Estado do git por caminho absoluto (para a árvore) e as pastas que têm algo mudado.
    pub(in crate::app) changed: HashMap<PathBuf, String>,
    pub(in crate::app) changed_dirs: HashSet<PathBuf>,
    pub(in crate::app) at: Option<Instant>,
    /// Já chegou alguma resposta do git para este projeto (antes disso a aba mostra "lendo").
    pub(in crate::app) loaded: bool,
    /// Consulta ao git em andamento, fora da tela.
    pub(in crate::app) rx: bg::BgSlot<Option<Vec<Change>>>,
    /// Filtro rápido na lista de mudanças.
    pub(in crate::app) filter: String,
    /// Filtro na aba Mudanças para mostrar só arquivos tocados na sessão atual.
    pub(in crate::app) session_only: bool,
    /// Mensagem de commit inline na aba Mudanças.
    pub(in crate::app) commit_msg: String,
    /// Commit git em andamento fora da thread da UI (hooks/assinatura não travam o app).
    pub(in crate::app) commit_rx: bg::BgSlot<(PathBuf, Result<String, String>)>,
    /// Confirmação de descarte por arquivo em 2 cliques.
    pub(in crate::app) discard_confirm: Option<String>,
    /// Branch git atual do diretório em uso (atualizado junto ao status git).
    pub(in crate::app) branch: Option<String>,
    /// Cache de caminhos relativos tocados pela sessão selecionada: `(sid, rev, ws_dir, proj_path, paths)`.
    pub(in crate::app) session_touched_cache: Option<SessionTouchedCache>,
}

pub(in crate::app) type SessionTouchedCache =
    (u64, u64, PathBuf, PathBuf, std::rc::Rc<HashSet<String>>);

#[derive(Default)]
pub(in crate::app) struct FileTree {
    pub(in crate::app) open_dirs: HashSet<PathBuf>,
    /// Pastas já lidas; compartilhadas para o desenho de cada quadro não copiar a lista.
    /// Por pasta aberta: as entradas e quantas ficaram de fora do limite por pasta.
    pub(in crate::app) dir_cache: HashMap<PathBuf, (std::sync::Arc<[Entry]>, usize)>,
    /// Filtro rápido na árvore de arquivos.
    pub(in crate::app) filter: String,
    /// Todos os caminhos do projeto (para busca rápida por nome/caminho), lidos fora da tela.
    pub(in crate::app) all_files: Option<Vec<String>>,
    pub(in crate::app) all_files_index: Option<workspace::FileIndex>,
    pub(in crate::app) all_files_rx: bg::BgSlot<Vec<String>>,
    /// A lista pode estar velha (o git mudou, ou pediram para atualizar): é lida de novo fora da
    /// tela, e a anterior segue à vista até a nova chegar (sem "Indexando…" piscando).
    pub(in crate::app) all_files_stale: bool,
    /// O filtro já aplicado: (texto, achados). Vale até o texto ou a lista mudarem.
    pub(in crate::app) hits: Option<(String, std::rc::Rc<[String]>)>,
    /// Pedir foco no campo de busca da aba Arquivos.
    pub(in crate::app) focus_filter: bool,
    /// Filtro "M": mostra só arquivos com alteração no git na aba Arquivos.
    pub(in crate::app) modified_only: bool,
}

pub(in crate::app) struct MemoryPane {
    /// Rascunho e tipo da nova entrada de memória durável do projeto (aba Contexto).
    pub(in crate::app) input: String,
    pub(in crate::app) kind: slim_core::memory::MemoryKind,
    /// Cache compartilhado sem cópia de `Vec` por quadro; recarregado em thread de fundo.
    pub(in crate::app) cache: Option<(
        PathBuf,
        Instant,
        std::sync::Arc<[slim_core::memory::MemoryEntry]>,
    )>,
    pub(in crate::app) rx: bg::BgSlot<(PathBuf, std::sync::Arc<[slim_core::memory::MemoryEntry]>)>,
}

impl Default for MemoryPane {
    fn default() -> Self {
        Self {
            input: String::new(),
            kind: slim_core::memory::MemoryKind::Command,
            cache: None,
            rx: bg::BgSlot::default(),
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct IndexState {
    /// Daemon nativo de índice do projeto (FSEvents + slab UTF-8 + trigramas) para a pasta ativa.
    pub(in crate::app) daemon: Option<std::sync::Arc<slim_core::project_index::ProjectIndexDaemon>>,
    pub(in crate::app) wake: Option<slim_core::project_index::WakeHookGuard>,
    pub(in crate::app) fs_epoch: u64,
    pub(in crate::app) git_epoch: u64,
}

pub(in crate::app) struct WsState {
    pub(in crate::app) project: Option<u64>,
    /// Pasta efetiva (projeto ou worktree da sessão) a que este cache pertence.
    pub(in crate::app) dir: Option<PathBuf>,
    pub(in crate::app) tab: Option<WsTab>,
    pub(in crate::app) preview: FilePreview,
    pub(in crate::app) diff: DiffView,
    pub(in crate::app) changes: ChangesView,
    pub(in crate::app) tree: FileTree,
    pub(in crate::app) memory: MemoryPane,
    pub(in crate::app) index: IndexState,
    /// Fração da largura ocupada pela lista no painel dividido (padrão 0,36).
    pub(in crate::app) split_frac: f32,
    /// Quebrar linhas longas na prévia de arquivo e no diff.
    pub(in crate::app) code_wrap: bool,
    /// Pedir foco no campo do terminal ao abrir a aba.
    pub(in crate::app) focus_term: bool,
    /// Instante (tempo do egui) do último clique em atualizar, para animar o ícone.
    pub(in crate::app) refresh_since: f64,
    /// Cache com TTL de 1 s para `project_index::aggregate_stats()` em "Detalhes técnicos".
    pub(in crate::app) idx_stats_cache:
        Option<(Instant, slim_core::project_index::ProjectIndexStats)>,
}

impl Default for WsState {
    fn default() -> Self {
        Self {
            project: None,
            dir: None,
            tab: None,
            preview: FilePreview::default(),
            diff: DiffView::default(),
            changes: ChangesView::default(),
            tree: FileTree::default(),
            memory: MemoryPane::default(),
            index: IndexState::default(),
            split_frac: 0.36,
            code_wrap: false,
            focus_term: false,
            refresh_since: f64::NEG_INFINITY,
            idx_stats_cache: None,
        }
    }
}

pub(in crate::app) struct SaveState {
    pub(in crate::app) state_path: Option<PathBuf>,
    pub(in crate::app) dirty: bool,
    pub(in crate::app) last_save: Instant,
    /// Revisões já existentes em disco ao abrir o app (evita regravar todas as sessões no 1º save).
    pub(in crate::app) initial_revs: HashMap<u64, u64>,
    /// Quem grava o arquivo fora da tela (criado no primeiro salvamento).
    pub(in crate::app) saver: Option<Saver>,
    /// O último salvamento falhou: a nova tentativa espera a próxima volta natural, sem acordar
    /// o app só para repetir o aviso.
    pub(in crate::app) failed: bool,
}

impl SaveState {
    pub(in crate::app) fn new(
        state_path: Option<PathBuf>,
        initial_revs: HashMap<u64, u64>,
    ) -> Self {
        Self {
            state_path,
            dirty: false,
            last_save: Instant::now(),
            initial_revs,
            saver: None,
            failed: false,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct ModelMenu {
    /// Menu de modelos: o que foi digitado na busca e o provedor aberto.
    pub(in crate::app) query: String,
    pub(crate) open: Option<slim_tui::api::LoginProvider>,
    /// Menu de modelos: cursor do teclado, a busca do quadro anterior e o grupo "Conectar outro provedor" aberto.
    pub(in crate::app) nav: ListNav,
    pub(in crate::app) query_seen: String,
    pub(in crate::app) more: bool,
    /// Direção e instante da última troca de aba de provedor no menu de modelos (animação de transição).
    pub(in crate::app) tab_anim: Option<(f64, f32)>,
}

#[derive(Default)]
pub(in crate::app) struct SidebarSearch {
    pub(in crate::app) query: String,
    /// Busca da sidebar já feita: o texto buscado e, por sessão, o que ela era, o resultado e o
    /// índice 1-based da mensagem que casou (0 se título ou sem match).
    pub(in crate::app) memo: (String, HashMap<u64, (SearchStamp, SearchMatch, usize)>),
    /// Cache exato dos ids que bateram para `(q, sessions_sig)` quando nada mudou entre quadros.
    pub(in crate::app) hits_cache: (String, u64, std::sync::Arc<HashSet<u64>>),
    /// Filtro Bloom 1024-bit de bigramas e trigramas ASCII por sessão (recalculado só quando `SearchStamp` muda).
    pub(in crate::app) blooms: HashMap<u64, (SearchStamp, [u64; 16])>,
    /// Filtro da busca da sidebar ("Rodando", "Não lidas", "Deste projeto").
    pub(in crate::app) filter: Option<SearchFilter>,
    pub(in crate::app) open: bool,
    pub(in crate::app) focus: bool,
    pub(in crate::app) show_archived: bool,
    /// Projeto sendo arrastado na sidebar para reordenar.
    pub(in crate::app) drag_project: Option<u64>,
}

pub(in crate::app) struct ThemeAnim {
    pub(in crate::app) palette: Palette,
    /// Tema de destino e, durante a troca, de onde a paleta veio e quando começou.
    pub(in crate::app) target: Option<Palette>,
    pub(in crate::app) fade: Option<(Palette, f64)>,
    /// Mistura suave entre tema claro (0.0) e escuro (1.0) durante `theme.fade`.
    pub(in crate::app) dark_t: f32,
}

impl Default for ThemeAnim {
    fn default() -> Self {
        Self {
            palette: theme::LIGHT,
            target: None,
            fade: None,
            dark_t: 0.0,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct DialogState {
    pub(in crate::app) dialog: Option<Dialog>,
    /// Entrada do diálogo aberto (tempo do egui), para a animação de surgimento.
    pub(in crate::app) since: Option<f64>,
    /// O diálogo que acabou de fechar e desde quando, enquanto ele some.
    pub(in crate::app) exit: Option<(Dialog, f64)>,
    /// Janela de escolher pasta aberta: o resultado chega por aqui, sem travar a interface.
    pub(in crate::app) folder_pick: bg::BgSlot<Option<PathBuf>>,
    /// Painel de anexar aberto: sessão de origem, projeto e arquivos escolhidos.
    pub(in crate::app) attach_pick: bg::BgSlot<(Option<u64>, u64, Option<Vec<PathBuf>>)>,
    /// Navegação por teclado na paleta rápida (⌘ P).
    pub(in crate::app) palette_nav: ListNav,
    /// "Desconectar" clicado: qual provedor espera a confirmação, e desde quando.
    pub(in crate::app) ask_disconnect: Option<(slim_tui::api::LoginProvider, Instant)>,
    /// O campo da chave de API acabou de abrir e deve receber o cursor.
    pub(in crate::app) focus_key: bool,
    pub(in crate::app) settings_tab: SettingsTab,
    /// Seção específica de Geral para rolar ao abrir (usado por screenshots).
    pub(in crate::app) settings_jump_section: Option<usize>,
    /// Aba das Configurações desenhada no último quadro e quando ela entrou (anima a troca).
    pub(in crate::app) settings_shown: Option<(SettingsTab, f64)>,
    /// Foco ativo antes da abertura do diálogo, para restaurar ao fechar.
    pub(in crate::app) opener_focus: Option<Id>,
    /// Se o foco inicial já foi movido para dentro do diálogo aberto.
    pub(in crate::app) focus_entered: bool,
}

#[derive(Default)]
pub(in crate::app) struct Terminals {
    /// Sessões reais de terminal (PTY + VT100) mantidas vivas por projeto (múltiplas abas).
    pub(in crate::app) sessions: HashMap<u64, Vec<crate::terminal::TerminalSession>>,
    /// Índice da aba de terminal ativa por projeto.
    pub(in crate::app) active: HashMap<u64, usize>,
    /// `(projeto, id_da_aba)` do terminal desenhado neste quadro.
    pub(in crate::app) shown: Option<(u64, u64)>,
    /// Último erro ao tentar abrir o terminal de um projeto.
    pub(in crate::app) errors: HashMap<u64, String>,
    /// Cache de scripts detectados no projeto para o menu "Executar" do terminal.
    pub(in crate::app) scripts_cache: term_extras::ScriptsCache,
}

#[derive(Default)]
pub(in crate::app) struct SwarmState {
    /// Swarms abertos (por id) e onde ficam as pastas deles.
    pub(in crate::app) engines: HashMap<String, crate::swarm::engine::Engine>,
    pub(in crate::app) root: PathBuf,
    /// Aviso do quadro para um agente que estava trabalhando; vai quando ele terminar (o mais
    /// novo substitui o anterior).
    pub(in crate::app) rings: HashMap<u64, String>,
    /// Última vez que o app olhou os quadros (sem turno acabando, no máximo a cada `SWARM_POLL`).
    pub(in crate::app) polled: Option<Instant>,
    /// Em quanto tempo o vigia do silêncio de algum swarm quer ser chamado de novo.
    pub(in crate::app) quiet: Option<Duration>,
    /// Sessões de swarm que você parou (o turno acaba sem reacordar o agente).
    pub(in crate::app) halted: HashSet<u64>,
    /// Painel do swarm: aba, filtros, replay e o que já foi medido para desenhar.
    pub(in crate::app) ui: swarm_panel::SwarmUi,
}

impl SwarmState {
    pub(in crate::app) fn new(root: PathBuf) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct TranscriptCache {
    /// Blocos de Markdown já analisados, para não re-analisar mensagens paradas a cada quadro.
    pub(in crate::app) md: HashMap<u64, (String, std::sync::Arc<[MdBlock]>)>,
    /// Estado incremental da resposta que está chegando em streaming (evita re-analisar o prefixo estável).
    pub(in crate::app) stream_md: Option<StreamMdState>,
    /// Estado incremental do raciocínio (`Msg::Thinking`) expandido em streaming.
    pub(in crate::app) think_stream_md: Option<ThinkStreamMdState>,
    /// Altura medida de mensagens finalizadas do agente, por `(sessão, índice)`.
    pub(in crate::app) msg_heights: HashMap<(u64, usize), HeightEntry>,
    /// Altura medida de mensagens da pessoa fora da tela, por `(sessão, índice)`.
    pub(in crate::app) user_heights: HashMap<(u64, usize), HeightEntry>,
    /// Os turnos de cada conversa aberta e a altura estável de cada um: um turno inteiro fora da
    /// tela vira um espaço só, sem passar por mensagem nenhuma dele (ver `TurnLayout`).
    pub(in crate::app) turn_layout: HashMap<u64, TurnLayout>,
    /// Busca dentro da conversa aberta (⌘F).
    pub(in crate::app) find: Option<Find>,
    /// Achados da busca na conversa: (sessão, `rev`, mensagens, texto buscado, índices).
    pub(in crate::app) find_hits: Option<FindHitsCache>,
    /// Instante da última atualização de `find_hits` (para limitar recomputação durante streaming).
    pub(in crate::app) find_hits_at: Option<Instant>,
}

#[derive(Default)]
pub(in crate::app) struct ComposerState {
    /// Arquivos anexados à próxima mensagem (caminho relativo ao projeto, ou absoluto se fora dele).
    pub(in crate::app) attachments: Vec<String>,
    /// Miniaturas dos anexos na barra de mensagem (limpas quando o anexo sai).
    pub(in crate::app) attach_thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Retângulo do campo de mensagem no último quadro: os menus dos chips se alinham a ele.
    pub(in crate::app) rect: Option<egui::Rect>,
    /// Menu do campo de mensagem ("/" e "@"): o destaque do teclado, o texto em que ele foi
    /// fechado com Esc (fica fechado até o texto mudar), a busca da lista à vista e onde ele está.
    pub(in crate::app) cmd_nav: ListNav,
    pub(in crate::app) cmd_hidden: Option<String>,
    pub(in crate::app) cmd_seen: String,
    pub(in crate::app) cmd_menu_rect: Option<egui::Rect>,
    /// Arquivos do projeto para o "@" (pasta, quando foram lidos, índice) e a leitura em andamento.
    pub(in crate::app) files_index:
        Option<(PathBuf, Instant, std::sync::Arc<workspace::FileIndex>)>,
    pub(in crate::app) files_gen: u64,
    pub(in crate::app) files_rx: bg::BgSlot<(PathBuf, workspace::FileIndex)>,
    /// A última busca do "@" (geração da lista, busca, resultado), para não refiltrar a cada quadro.
    pub(in crate::app) mention_hits: (u64, String, Vec<String>),
    /// Focar o campo de mensagem no próximo quadro (ex.: "Continuar em sessão nova").
    pub(in crate::app) focus: bool,
    /// Skills do projeto para o menu "/": a pasta, quando foram lidas e a lista (nome, descrição).
    pub(in crate::app) skills_index: Option<(PathBuf, Instant, SkillsList)>,
    pub(in crate::app) skills_rx: bg::BgSlot<(PathBuf, Vec<(String, String)>)>,
    /// Branch do git do projeto da tela nova (pasta, quando foi lido, nome).
    pub(in crate::app) branch: Option<(PathBuf, Instant, Option<String>)>,
    /// A primeira mensagem da fila leva anexo? (sessão, texto, resposta), para não ler o disco a
    /// cada quadro.
    pub(in crate::app) head_attached: Option<(u64, String, bool)>,
    /// Instante da última troca de modo (dá um micro-destaque suave no chip do composer).
    pub(in crate::app) mode_changed_at: Option<Instant>,
    /// Retângulo externo unificado da bandeja (`dock` + campo) para ancorar toasts e menus.
    pub(in crate::app) tray_rect: Option<egui::Rect>,
    /// Navegação pelo histórico de prompts da sessão com ↑ / ↓ (preserva o rascunho atual).
    pub(in crate::app) history_idx: Option<usize>,
    pub(in crate::app) history_stash: String,
}

pub struct App {
    pub store: Store,
    pub(in crate::app) save: SaveState,
    pub composer: String,
    /// Projeto escolhido na tela "nova sessão" (sem sessão aberta).
    pub draft_project: Option<u64>,
    pub(in crate::app) sidebar: SidebarSearch,
    pub(in crate::app) dlg: DialogState,
    pub runs: HashMap<u64, RunHandle>,
    /// Execuções que já concluíram (a tela já liberou a sessão) e só falta o processo sair; com a
    /// hora da conclusão até o app pedir o fim de quem demora (depois, `None`).
    pub closing: HashMap<u64, (RunHandle, Option<Instant>)>,
    /// Mensagem já na conversa esperando o agente anterior sair para começar.
    pub(in crate::app) waiting: HashMap<u64, String>,
    /// Mensagem restaurada de `Session::waiting` ao abrir (já na conversa e expandida), pausada
    /// até a pessoa confirmar e retomada direto com `start_run`.
    pub(in crate::app) waiting_held: HashMap<u64, String>,
    /// Rótulo visível capturado ao restaurar `waiting_held` para que comandos posteriores (como
    /// `/jobs` ou `/compact` via `push_command`) não troquem o título na bandeja da fila.
    pub(in crate::app) waiting_held_labels: HashMap<u64, String>,
    /// Pedido do agente esperando a pessoa (permissão, pergunta), por sessão.
    pub(in crate::app) asks: HashMap<u64, PendingAsk>,
    /// Permissões dadas com "Sempre nesta conversa": (sessão, o pedido exato).
    pub(in crate::app) always: HashSet<(u64, String)>,
    /// Estado ortogonal de UI por sessão (bandeja, pin de scroll, avisos, handoff).
    pub(in crate::app) session_ui: HashMap<u64, SessionUi>,
    /// O que se tira da entrada de cada passo (lida uma vez, não a cada quadro), por (sessão, índice).
    pub(in crate::app) tool_facts: HashMap<(u64, usize), std::sync::Arc<ToolFacts>>,
    /// Cache de resumo e estatísticas de grupos `SmartGroup::CodeMode` por `(sid, idx)`.
    pub(in crate::app) codemode_summaries: HashMap<(u64, usize), CodeModeSummaryEntry>,
    /// Cache de grupos semânticos de passos por turno (`work_group`) para evitar recomputar por frame.
    pub(in crate::app) work_group_cache: HashMap<WorkGroupKey, WorkGroupValue>,
    /// Cache de `plan_visible` por sessão (`sid -> (sess.rev, visible)`) para evitar `serde_json` a 60 Hz.
    pub(in crate::app) plan_visible_cache: HashMap<u64, (u64, bool)>,
    pub(in crate::app) ws: WsState,
    /// Estado preservado do painel lateral por id de projeto.
    pub(in crate::app) ws_saved: HashMap<u64, WsState>,
    pub(in crate::app) toasts: Vec<Toast>,
    pub(in crate::app) theme: ThemeAnim,
    pub drawn: Drawn,
    /// Mensagens escritas enquanto o agente trabalhava, na ordem; vão quando ele terminar, uma
    /// por vez. Textos comuns seguidos viram um item só; um comando (`/…`, `!…`) é sempre um
    /// item próprio (nunca se junta a outro texto). Nenhuma lista fica vazia no mapa.
    pub(in crate::app) queued: HashMap<u64, Vec<String>>,
    /// Sessões que a pessoa parou: a fila delas espera ela mandar (como a fila pausada do terminal).
    pub(in crate::app) queue_held: HashSet<u64>,
    /// Sessões do Slim que precisam de recuperação para continuar (ver `recover_card`).
    pub(in crate::app) recover: HashMap<u64, Recover>,
    /// Fechar a janela com comandos em segundo plano rodando já foi confirmado.
    pub(in crate::app) close_confirmed: bool,
    /// O que o agente faz agora ("Conectando ao provedor"), por sessão: passa, não é salvo.
    pub(in crate::app) activity: HashMap<u64, String>,
    /// Sessões com parada solicitada aguardando o motor encerrar: feedback imediato na tela.
    pub(in crate::app) stopping: HashSet<u64>,
    /// Sessões com `/compact` (ocioso ou em voo) em andamento: impede cliques duplos e bolhas repetidas.
    pub(in crate::app) compacting: HashSet<u64>,
    /// Sessões cujo run ativo não é um turno de prompt (`/compact` ocioso ou `!cmd`):
    /// não dispara `turn_ended` no Swarm nem limpa `role_prompt_pending`.
    pub(in crate::app) non_turn_runs: HashSet<u64>,
    /// As últimas linhas do comando que roda agora (o progresso do Slim), por sessão: passa, não é salvo.
    pub(in crate::app) live_tail: HashMap<u64, Vec<String>>,
    /// Conversa aberta e onde começam as mensagens que a pessoa ainda não tinha visto nela.
    pub(in crate::app) new_from: Option<(u64, Option<usize>)>,
    /// Conexão com o provedor pausada esperando "Tentar de novo", com o motivo, por sessão.
    pub(in crate::app) paused: HashMap<u64, String>,
    pub(in crate::app) swarm: SwarmState,
    /// A espera que o `background` pediu por último (ver `next_poll`).
    pub(in crate::app) poll: Option<Duration>,
    pub(in crate::app) auto_open: HashSet<(u64, usize)>,
    /// Blocos que já recolheram sozinhos (uma vez só: depois, quem manda é a pessoa).
    pub(in crate::app) auto_closed: HashSet<(u64, usize)>,
    /// Blocos que a pessoa abriu ou fechou manualmente (o auto-recolhimento nunca sobrescreve).
    pub(in crate::app) user_toggled_work: HashSet<(u64, usize)>,
    pub(in crate::app) user_name: String,
    pub(in crate::app) user_initials: String,
    /// Vigia de cada agente em execução (regras do vigia nativo do original, ver watchdog.rs).
    pub(in crate::app) watch: HashMap<u64, Watch>,
    pub(in crate::app) clock0: Instant,
    /// Transição de página: qual tela está aberta e desde quando (tempo do egui, em s).
    pub(in crate::app) view_key: Option<Option<u64>>,
    /// Projeto associado à tela de nova sessão quando `selected_session == None`.
    pub(in crate::app) view_project: Option<u64>,
    /// Texto e anexos que ficaram no campo de cada sessão (`None`: tela de nova sessão) ao sair dela.
    pub(in crate::app) drafts: HashMap<Option<u64>, (String, Vec<String>)>,
    /// Rascunhos da tela de nova sessão isolados por projeto (impede vazar anexos entre projetos).
    pub(in crate::app) project_drafts: HashMap<u64, (String, Vec<String>)>,
    pub(in crate::app) view_since: f64,
    /// O painel ao lado da conversa mostra o swarm (senão, o projeto), e desde quando (tempo do
    /// egui): a troca esmaece a entrada.
    pub(in crate::app) panel_swarm: bool,
    pub(in crate::app) panel_since: f64,
    pub(in crate::app) model_menu: ModelMenu,
    /// Quando cada menu flutuante apareceu, de que ponto ele cresce e a direção vertical do slide.
    pub(in crate::app) popup_seen: HashMap<Id, (f64, egui::Pos2, f32)>,
    /// Zoom aplicado por último (para notar quando ⌘ + / ⌘ − o mudam).
    pub(in crate::app) zoom_applied: f32,
    /// Um agente terminou: pedir atenção no próximo quadro, se a janela estiver em segundo plano.
    pub(in crate::app) attention: bool,
    /// Último pré-aquecimento do motor: janela em foco, rascunho não vazio e quando disparou.
    pub(in crate::app) prewarm_mark: (bool, bool, Instant),
    /// Próxima verificação agendada de keep-alive (evita travas/syscalls a cada quadro da UI).
    pub(in crate::app) keep_alive_next_check: Option<(Option<u64>, Instant)>,
    /// Avisos para a notificação do sistema (título da sessão, o que houve), mostrados só com a
    /// janela fora de foco.
    pub(in crate::app) notices: Vec<(String, String)>,
    pub(in crate::app) toast_layers: Vec<Id>,
    /// Sessões saindo da lista ao arquivar: a linha encolhe e só então vira arquivada.
    pub(in crate::app) archiving: HashMap<u64, f64>,
    /// Sessões recém-desarquivadas: entram crescendo suavemente na lista.
    pub(in crate::app) unarchived_at: HashMap<u64, f64>,
    /// Último tempo `egui` visto no quadro (usado para timestamps determinísticos de animações).
    pub(in crate::app) ui_time: f64,
    /// Progresso atual de abertura da sidebar (0 = trilho, 1 = aberta) para sincronizar o cabeçalho.
    pub(in crate::app) sidebar_open_t: f32,
    /// Login do Slim: provedores conectados, o que está em uso e os modelos (ver accounts.rs).
    pub(in crate::app) accounts: crate::accounts::Accounts,
    /// Logos dos provedores, carregados na primeira vez em que aparecem.
    pub(in crate::app) logos: HashMap<&'static str, providers::Logo>,
    pub(in crate::app) comp: ComposerState,
    /// ⇧Tab no campo de mensagem (interceptado antes do egui mover o foco): troca o modo.
    pub cycle_mode: bool,
    pub(in crate::app) tcache: TranscriptCache,
    /// Respostas recentes do disco (`fs_kind`).
    pub(in crate::app) fs_seen: std::cell::RefCell<HashMap<PathBuf, (Instant, FsKind)>>,
    /// Gasto somado por sessão (`session_spend`).
    pub(in crate::app) spend: std::cell::RefCell<HashMap<u64, SpendCache>>,
    /// IDs de jobs já registrados na timeline por sessão (`jobs_part`), evitando varredura O(M) por quadro.
    pub(in crate::app) job_notice_cache: std::cell::RefCell<JobNoticeCache>,
    /// Estado dos planos de fundo (shaders OpenGL, imagens e papéis importados).
    pub(in crate::app) backdrop: BackdropState,
    /// Estado da aba Configurações → MCP (snapshot, polling em tempo real e formulário de adição).
    pub(in crate::app) mcp_ui: mcp::McpUiState,
    /// Estado de UI dos subagentes avulsos em tempo real (sidebar, faixa ativa e visão focada).
    pub(in crate::app) subagent_ui: subagents::SubagentUiState,
    /// Quanto a área da conversa ainda vai perder (ou acabou de ganhar) com as colunas laterais
    /// deslizando neste quadro. A coluna do texto usa a largura de "tudo aberto" enquanto isso:
    /// a conversa só recentraliza em vez de quebrar as linhas de novo a cada quadro.
    pub(in crate::app) slide_pending: f32,
    /// Passo atual do aquecimento gradual do atlas de fontes (`None` quando terminou para a escala atual).
    pub(in crate::app) glyph_warm_step: Option<usize>,
    /// Escala (`pixels_per_point` em bits) para a qual o atlas de fontes já foi aquecido.
    pub(in crate::app) glyph_warm_scale: u32,
    pub(in crate::app) term: Terminals,
    /// Impede o computador de suspender enquanto há trabalho rodando (com folga após terminar).
    pub(in crate::app) awake: crate::awake::AwakeGuard,
    /// Comentários inline de revisão de diff e faixa de revisão acima do composer.
    pub(in crate::app) review: review::ReviewState,
    /// Estado de UI das sessões isoladas em git worktree (lanes).
    pub(in crate::app) lanes: lanes::LaneUiState,
    /// Assistentes em segundo plano (títulos automáticos, sugestão de commit e revisão de turno).
    pub(in crate::app) assist: assist::AssistState,
}

/// Cache de até duas larguras recentes `(largura, altura)` para evitar recalcular quebras de linha.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::app) struct TwoWidths([(f32, f32); 2]);

impl TwoWidths {
    pub(in crate::app) fn get(&self, w: f32, tol: f32) -> Option<f32> {
        self.0
            .iter()
            .find_map(|&(cw, ch)| (cw > 0.0 && (cw - w).abs() < tol).then_some(ch))
    }

    pub(in crate::app) fn record(&mut self, w: f32, h: f32, tol: f32) {
        if (self.0[0].0 - w).abs() < tol {
            self.0[0] = (w, h);
        } else {
            self.0 = [(w, h), self.0[0]];
        }
    }
}

/// Alturas medidas de uma mensagem da conversa, guardando até duas larguras recentes (ex.: com o
/// painel lateral aberto e fechado) para não refazer a quebra de linhas fora da tela ao deslizar.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct HeightEntry {
    pub(in crate::app) len: usize,
    pub(in crate::app) sig: u64,
    pub(in crate::app) flags: u8,
    pub(in crate::app) sizes: TwoWidths,
}

impl HeightEntry {
    pub(in crate::app) fn flags(a: bool, b: bool, c: bool) -> u8 {
        u8::from(a) | (u8::from(b) << 1) | (u8::from(c) << 2)
    }

    pub(in crate::app) fn get(&self, len: usize, sig: u64, flags: u8, avail_w: f32) -> Option<f32> {
        if self.len != len || self.sig != sig || self.flags != flags {
            return None;
        }
        self.sizes.get(avail_w, 1.0)
    }

    pub(in crate::app) fn record(
        map: &mut HashMap<(u64, usize), Self>,
        key: (u64, usize),
        len: usize,
        sig: u64,
        flags: u8,
        avail_w: f32,
        h: f32,
    ) {
        if map.len() >= 2000 && !map.contains_key(&key) {
            map.clear();
        }
        match map.get_mut(&key) {
            Some(e) if e.len == len && e.sig == sig && e.flags == flags => {
                e.sizes.record(avail_w, h, 1.0)
            }
            _ => {
                map.insert(
                    key,
                    Self {
                        len,
                        sig,
                        flags,
                        sizes: TwoWidths([(avail_w, h), (0.0, 0.0)]),
                    },
                );
            }
        }
    }
}

/// Um turno da conversa: da mensagem da pessoa até a próxima (o que vem antes da primeira é um
/// turno também). É a unidade que o transcript pula quando está fora da tela.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct TurnSeg {
    pub(in crate::app) start: u32,
    pub(in crate::app) len: u32,
    /// Assinatura barata do conteúdo (tipo e tamanhos de cada mensagem): mudou, mede de novo.
    pub(in crate::app) sig: u64,
    /// Tem erro ou passo que falhou: as ações deles mudam com o agente rodando ou parado.
    pub(in crate::app) busy_dep: bool,
    /// Começa com uma mensagem da pessoa, e a hora dela (0 = sem hora): pular o turno não
    /// precisa abrir a mensagem.
    pub(in crate::app) from_user: bool,
    pub(in crate::app) user_at: u64,
    /// Houve edição de arquivo bem-sucedida neste turno (destaque no minimapa).
    pub(in crate::app) edited: bool,
    /// Houve erro de ferramenta ou status neste turno (destaque no minimapa).
    pub(in crate::app) has_error: bool,
    /// Alturas estáveis em até duas larguras (ex.: com o painel lateral aberto e fechado).
    pub(in crate::app) sizes: TwoWidths,
    /// A última medida (largura, altura); repetida no quadro seguinte, vira estável.
    pub(in crate::app) last: (f32, f32),
    /// O balão da pessoa, relativo ao canto do turno (⌥↑ / ⌥↓ acham turnos que não foram desenhados).
    pub(in crate::app) user: Option<egui::Rect>,
    /// Desenhado recolhido (turno antigo, numa linha) no último quadro.
    pub(in crate::app) folded: bool,
}

impl TurnSeg {
    pub(in crate::app) fn height(&self, w: f32) -> Option<f32> {
        self.sizes.get(w, 0.5)
    }

    pub(in crate::app) fn clear_heights(&mut self) {
        self.sizes = TwoWidths::default();
        self.last = (0.0, 0.0);
    }

    /// Recolher ou abrir muda a altura: as medidas guardadas deixam de valer.
    pub(in crate::app) fn set_folded(&mut self, folded: bool) {
        if self.folded != folded {
            self.folded = folded;
            self.clear_heights();
        }
    }

    /// Guarda a medida deste quadro. Só a que se repete em dois quadros seguidos vale como
    /// estável: uma animação (bloco abrindo, mensagem entrando) muda a altura a cada quadro.
    pub(in crate::app) fn measured(&mut self, w: f32, h: f32) {
        let same = (self.last.0 - w).abs() < 0.5 && (self.last.1 - h).abs() < 0.01;
        self.last = (w, h);
        let slot = self
            .sizes
            .0
            .iter()
            .position(|&(cw, _)| cw > 0.0 && (cw - w).abs() < 0.5);
        match (same, slot) {
            (true, Some(k)) => self.sizes.0[k] = (w, h),
            (true, None) => self.sizes = TwoWidths([(w, h), self.sizes.0[0]]),
            (false, Some(k)) => self.sizes.0[k] = (0.0, 0.0),
            (false, None) => {}
        }
    }
}

/// O que muda a altura de todos os turnos de uma vez (a largura fica em cada `TurnSeg`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::app) struct TurnKey {
    pub(in crate::app) ppp: u32,
    pub(in crate::app) zoom: u32,
    pub(in crate::app) compact: bool,
    pub(in crate::app) collapse_lead_ins: bool,
    /// O dia de hoje: os separadores de dia dependem dele.
    pub(in crate::app) today: i64,
}

pub(in crate::app) type JobNoticeCache = HashMap<u64, (u64, usize, HashSet<String>)>;

pub(in crate::app) type CodeModeSummaryEntry = (
    (usize, usize, usize, bool),
    String,
    Option<(usize, usize)>,
    Option<String>,
);

/// Metadados derivados e cacheados por turno (atualizados só quando o turno muda).
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct TurnMeta {
    pub(in crate::app) files: Vec<TurnFile>,
    pub(in crate::app) minimap_preview: String,
    pub(in crate::app) reply_preview: String,
    pub(in crate::app) step_count: u16,
    pub(in crate::app) file_count: u16,
    pub(in crate::app) error_count: u16,
    pub(in crate::app) reply_idx: Option<usize>,
    pub(in crate::app) status_idx: Option<usize>,
    pub(in crate::app) headings: Vec<(u8, String)>,
}

fn clean_md_heading_text(raw: &str) -> Option<(u8, String)> {
    let trimmed = raw.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?.trim();
    if rest.is_empty() {
        return None;
    }
    Some((hashes as u8, rest.to_string()))
}

fn extract_turn_headings(text: &str) -> Vec<(u8, String)> {
    if text.len() <= 1200 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut in_fence: Option<u8> = None;
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(ch) = in_fence {
            if t.bytes().take_while(|&b| b == ch).count() >= 3 {
                in_fence = None;
            }
            continue;
        }
        if t.starts_with("```") {
            in_fence = Some(b'`');
            continue;
        }
        if t.starts_with("~~~") {
            in_fence = Some(b'~');
            continue;
        }
        if let Some(h) = clean_md_heading_text(t) {
            out.push(h);
        }
    }
    out
}

fn extract_reply_preview(text: &str) -> String {
    for raw in text.lines() {
        let t = raw.trim();
        if t.is_empty()
            || t.starts_with("```")
            || t.starts_with("~~~")
            || t.chars()
                .all(|c| c == '-' || c == '=' || c == '*' || c == '_')
        {
            continue;
        }
        let cleaned = t
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches(['-', '*', '>', '`'])
            .trim_start();
        if !cleaned.is_empty() {
            return minimap::first_line_preview(cleaned, 96);
        }
    }
    String::new()
}

/// Os turnos de uma conversa como o transcript os mediu. Com a conversa parada (`rev` igual),
/// conferir isto custa O(1); o desenho passa só pelos turnos perto da tela.
#[derive(Debug, Default)]
pub(in crate::app) struct TurnLayout {
    pub(in crate::app) rev: u64,
    pub(in crate::app) len: usize,
    pub(in crate::app) key: TurnKey,
    pub(in crate::app) busy: bool,
    pub(in crate::app) force_full: bool,
    pub(in crate::app) segs: Vec<TurnSeg>,
    pub(in crate::app) meta: Vec<TurnMeta>,
    /// Mensagens da pessoa e respostas do agente (o botão "ir para o fim" conta as novas).
    pub(in crate::app) talk: usize,
    /// Mensagens de `talk` contadas no último turno (para atualização incremental O(1) em streaming).
    last_turn_talk: usize,
}

impl TurnLayout {
    /// Põe os turnos em dia com as mensagens. Só relê a conversa quando ela pode ter mudado; um
    /// turno que continua igual (mesmo lugar, mesma assinatura) mantém as alturas.
    /// Durante streaming (`busy`), reprocessa apenas o último turno em O(1) sobre o histórico.
    pub(in crate::app) fn sync_with_facts(
        &mut self,
        msgs: &[Msg],
        rev: u64,
        key: TurnKey,
        busy: bool,
        mut facts_for: impl FnMut(usize, &str, &str) -> std::sync::Arc<ToolFacts>,
    ) {
        let fresh = self.segs.is_empty() && !msgs.is_empty();
        let forced = std::mem::take(&mut self.force_full);
        if fresh || forced || self.rev != rev || self.len != msgs.len() {
            let can_incremental = !fresh
                && !forced
                && busy
                && self.busy
                && msgs.len() >= self.len
                && self.segs.last().is_some_and(|last| {
                    let s = last.start as usize;
                    s < msgs.len() && matches!(msgs[s], Msg::User { .. }) == last.from_user
                });
            self.rev = rev;
            self.len = msgs.len();
            let (mut segs, mut meta_vec, old, mut old_meta, mut i, mut talk) = if can_incremental {
                let last_old = self.segs.pop();
                let last_old_meta = self.meta.pop();
                let start = last_old.as_ref().map_or(0, |s| s.start as usize);
                let base_talk = self.talk.saturating_sub(self.last_turn_talk);
                let segs = std::mem::take(&mut self.segs);
                let meta_vec = std::mem::take(&mut self.meta);
                let old = last_old.into_iter().collect::<Vec<_>>();
                let old_meta = last_old_meta.into_iter().collect::<Vec<_>>();
                (segs, meta_vec, old, old_meta, start, base_talk)
            } else {
                let old = std::mem::take(&mut self.segs);
                let old_meta = std::mem::take(&mut self.meta);
                let segs = Vec::with_capacity(old.len() + 1);
                let meta_vec = Vec::with_capacity(old.len() + 1);
                (segs, meta_vec, old, old_meta, 0usize, 0usize)
            };
            let old_base = segs.len();
            let mut last_turn_talk = 0usize;
            while i < msgs.len() {
                let start = i;
                let mut turn_talk = 0usize;
                let mut sig =
                    crate::util::Fnv64::seeded((start as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                let mut busy_dep = false;
                let mut edited = false;
                let mut has_error = false;
                loop {
                    let (tag, a, b, c) = match &msgs[i] {
                        Msg::User { text, at_ms, model } => {
                            turn_talk += 1;
                            (1u64, text.len() as u64, *at_ms, model.len() as u64)
                        }
                        Msg::Assistant { text } => {
                            turn_talk += 1;
                            (2, text.len() as u64, 0, 0)
                        }
                        Msg::Thinking { text, at_ms } => (3, text.len() as u64, *at_ms, 0),
                        Msg::Tool {
                            name,
                            input,
                            output,
                            is_error,
                            ended_ms,
                            ..
                        } => {
                            busy_dep |= *is_error;
                            has_error |= *is_error;
                            edited |= !*is_error && is_edit_tool(name);
                            (
                                4 | (u64::from(*is_error) << 8) | (name.len() as u64) << 16,
                                input.len() as u64,
                                output.as_ref().map_or(u64::MAX, |o| o.len() as u64),
                                *ended_ms,
                            )
                        }
                        Msg::Status {
                            text,
                            is_error,
                            at_ms,
                        } => {
                            busy_dep |= *is_error;
                            has_error |= *is_error;
                            (
                                5 | (u64::from(*is_error) << 8),
                                text.len() as u64,
                                *at_ms,
                                0,
                            )
                        }
                    };
                    for v in [tag, a, b, c] {
                        sig.u64(v);
                    }
                    i += 1;
                    if i >= msgs.len() || matches!(msgs[i], Msg::User { .. }) {
                        break;
                    }
                }
                talk += turn_talk;
                last_turn_talk = turn_talk;
                let sig = sig.finish_u64();
                let len = (i - start) as u32;
                let (from_user, user_at) = match &msgs[start] {
                    Msg::User { at_ms, .. } => (true, *at_ms),
                    _ => (false, 0),
                };
                let old_pos = segs.len().saturating_sub(old_base);
                let kept_idx = old
                    .get(old_pos)
                    .filter(|o| o.start as usize == start && o.len == len && o.sig == sig)
                    .map(|_| old_pos);
                let seg = match kept_idx {
                    Some(oi) => TurnSeg {
                        busy_dep,
                        from_user,
                        user_at,
                        edited,
                        has_error,
                        ..old[oi]
                    },
                    None => TurnSeg {
                        start: start as u32,
                        len,
                        sig,
                        busy_dep,
                        from_user,
                        user_at,
                        edited,
                        has_error,
                        sizes: TwoWidths::default(),
                        last: (0.0, 0.0),
                        user: None,
                        folded: false,
                    },
                };
                let tmeta = match kept_idx.and_then(|oi| old_meta.get_mut(oi)) {
                    Some(prev_meta) => std::mem::take(prev_meta),
                    None => {
                        let mut m = TurnMeta::default();
                        if let Msg::User { text, .. } = &msgs[start] {
                            m.minimap_preview = minimap::first_line_preview(text, 90);
                        }
                        for (idx, msg) in msgs.iter().enumerate().take(i).skip(start) {
                            match msg {
                                Msg::Tool {
                                    name,
                                    input,
                                    is_error,
                                    ..
                                } => {
                                    m.step_count = m.step_count.saturating_add(1);
                                    if *is_error {
                                        m.error_count = m.error_count.saturating_add(1);
                                    } else {
                                        let f = facts_for(idx, name, input);
                                        add_turn_files(&mut m.files, &f.files, f.stats);
                                    }
                                }
                                Msg::Assistant { text } => {
                                    m.reply_idx = Some(idx);
                                    m.reply_preview = extract_reply_preview(text);
                                    m.headings = extract_turn_headings(text);
                                }
                                Msg::Status { is_error, .. } => {
                                    if *is_error {
                                        m.error_count = m.error_count.saturating_add(1);
                                    }
                                    m.status_idx = Some(idx);
                                }
                                _ => {}
                            }
                        }
                        m.file_count = m.files.len().min(usize::from(u16::MAX)) as u16;
                        m
                    }
                };
                segs.push(seg);
                meta_vec.push(tmeta);
            }
            self.segs = segs;
            self.meta = meta_vec;
            self.talk = talk;
            self.last_turn_talk = last_turn_talk;
        }
        if self.key != key {
            self.key = key;
            for s in &mut self.segs {
                s.clear_heights();
            }
        }
        if self.busy != busy {
            self.busy = busy;
            for s in self.segs.iter_mut().filter(|s| s.busy_dep) {
                s.clear_heights();
            }
        }
    }
}

/// Conversas com os turnos medidos guardados ao mesmo tempo (as outras medem de novo ao abrir).
pub(in crate::app) const TURN_LAYOUTS_MAX: usize = 8;

/// Por quanto tempo vale a resposta do disco em `App::fs_kind`.
pub(in crate::app) const FS_KIND_TTL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum FsKind {
    Dir,
    File,
    Other,
    Missing,
}

/// Mensagens por pedaço do `SpendCache`.
pub(in crate::app) const SPEND_CHUNK: usize = 128;
/// Sessões com o gasto guardado ao mesmo tempo (passou disso, soma de novo quando pedirem).
pub(in crate::app) const SPEND_SESSIONS_MAX: usize = 256;

/// O gasto somado de uma sessão (tokens e US$), guardado por pedaços da conversa. Com a conversa
/// parada (`rev` igual) responder custa O(1); quando ela muda, só o pedaço cujas linhas de status
/// mudaram é lido de novo (o resto da conferência é uma passada só de inteiros).
#[derive(Debug, Default)]
pub(in crate::app) struct SpendCache {
    pub(in crate::app) rev: u64,
    pub(in crate::app) len: usize,
    pub(in crate::app) was_busy: bool,
    /// Por pedaço: assinatura das linhas de status, tokens e custo.
    pub(in crate::app) chunks: Vec<(u64, u64, f64)>,
    pub(in crate::app) tokens: u64,
    pub(in crate::app) cost: f64,
}

impl SpendCache {
    pub(in crate::app) fn sync(&mut self, msgs: &[Msg], rev: u64, busy: bool) -> (u64, f64) {
        if self.rev == rev
            && self.len == msgs.len()
            && self.chunks.len() == msgs.len().div_ceil(SPEND_CHUNK)
        {
            self.was_busy = busy;
            return (self.tokens, self.cost);
        }
        let incremental_tail =
            busy && self.was_busy && msgs.len() >= self.len && !self.chunks.is_empty();
        let start_chunk = if incremental_tail {
            self.chunks.len() - 1
        } else {
            0
        };
        self.rev = rev;
        self.len = msgs.len();
        self.was_busy = busy;
        self.chunks.truncate(msgs.len().div_ceil(SPEND_CHUNK));
        let mut changed = false;
        for (offset, chunk) in msgs[start_chunk * SPEND_CHUNK..]
            .chunks(SPEND_CHUNK)
            .enumerate()
        {
            let k = start_chunk + offset;
            let mut h = crate::util::Fnv64::new();
            for (i, m) in chunk.iter().enumerate() {
                if let Msg::Status { text, at_ms, .. } = m {
                    for v in [i as u64 + 1, text.len() as u64, *at_ms] {
                        h.u64(v);
                    }
                }
            }
            let sig = h.finish_u64();
            if self.chunks.get(k).is_none_or(|c| c.0 != sig) {
                let fresh = (sig, session_tokens(chunk), session_cost(chunk));
                match self.chunks.get_mut(k) {
                    Some(c) => *c = fresh,
                    None => self.chunks.push(fresh),
                }
                changed = true;
            }
        }
        if !incremental_tail || changed {
            self.tokens = self.chunks.iter().fold(0, |a, c| a.saturating_add(c.1));
            self.cost = self.chunks.iter().map(|c| c.2).sum();
        }
        (self.tokens, self.cost)
    }
}

/// Transição recente entre `Code Mode` e outro modo numa sessão que já tem histórico de ferramentas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct ModeTransitionHint {
    pub(in crate::app) from: Autonomy,
    pub(in crate::app) to: Autonomy,
}

/// Contexto herdado de outra sessão, mantido como chip compacto no composer até o envio.
#[derive(Clone, Debug)]
pub(in crate::app) struct PendingHandoff {
    pub(in crate::app) from_sid: u64,
    pub(in crate::app) from_title: String,
    pub(in crate::app) summary: String,
    pub(in crate::app) files: Vec<(String, bool)>,
    pub(in crate::app) expanded: bool,
}

/// Estado incremental do Markdown durante o streaming de uma mensagem do agente.
pub(in crate::app) struct StreamMdState {
    pub(in crate::app) sid: u64,
    pub(in crate::app) msg_idx: usize,
    pub(in crate::app) counted_bytes: usize,
    pub(in crate::app) counted_chars: usize,
    pub(in crate::app) stable_bytes: usize,
    pub(in crate::app) stable_blocks: Vec<MdBlock>,
    pub(in crate::app) last_shown_chars: usize,
    pub(in crate::app) last_shown_bytes: usize,
}

/// Estado incremental do Markdown durante o streaming de um bloco de raciocínio expandido.
#[derive(Default)]
pub(in crate::app) struct ThinkStreamMdState {
    pub(in crate::app) sid: u64,
    pub(in crate::app) msg_idx: usize,
    pub(in crate::app) last_len: usize,
    pub(in crate::app) last_sig: u64,
    pub(in crate::app) stable_bytes: usize,
    pub(in crate::app) stable_blocks: Vec<MdBlock>,
    pub(in crate::app) tail_blocks: Vec<MdBlock>,
}

/// O que uma sessão era quando a busca a leu (ver `App::search_hits`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct SearchStamp {
    pub(in crate::app) messages: usize,
    pub(in crate::app) updated_ms: u64,
    pub(in crate::app) title_hash: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum SettingsTab {
    #[default]
    General,
    Backdrop,
    Providers,
    Mcp,
    Projects,
    Shortcuts,
    About,
}

/// Nome da pessoa no computador (macOS/Unix: `getpwuid` direto sem fork de `id -F`).
pub(in crate::app) fn user_name() -> String {
    #[cfg(unix)]
    {
        // SAFETY: `geteuid` e `getpwuid` são chamadas POSIX padrão; copiamos os bytes
        // imediatamente antes de retornar (e rodamos na thread principal do boot).
        let gecos = unsafe {
            let pw = libc::getpwuid(libc::geteuid());
            if pw.is_null() || (*pw).pw_gecos.is_null() {
                None
            } else {
                let raw = std::ffi::CStr::from_ptr((*pw).pw_gecos).to_string_lossy();
                let full = raw.split(',').next().unwrap_or("").trim();
                (!full.is_empty()).then(|| full.to_owned())
            }
        };
        if let Some(full) = gecos {
            return full;
        }
    }
    #[cfg(not(unix))]
    {
        let full = std::process::Command::new("id")
            .arg("-F")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if let Some(full) = full.filter(|s| !s.is_empty()) {
            return full;
        }
    }
    std::env::var("USER")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Você".into())
}
